import { chatNoticeRead } from "../chatNoticeRead";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,MemberFilter,MemberPreview,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupMemberBanAccess,groupMemberBanSession,type MemberBanAction } from "./groupMemberBan";
import "./group-metadata.css";
export function useGroupMemberBan({client,row,account,plugin,items,filter,listReady}:{client:CoreClient;row:ChatSummary;account?:AccountSummary|null;plugin?:PluginSummary|null;items:MemberPreview[];filter:MemberFilter;listReady:boolean}){
  const {t}=useLocale(),base=groupMemberBanAccess(client,account,plugin,row),permission={...base,accountLabel:base.accountLabel==="Selected account"?t("Selected account"):base.accountLabel},access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupMemberBanSession(client,row.thread,()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0);
  useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);}).then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active)session.invalidate(true);});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,session,row.thread.accountId]);
  useLayoutEffect(()=>session.invalidate(true),[session,permission.read,permission.set,permission.scope,permission.accountLabel]);
  useLayoutEffect(()=>session.setRows(listReady?items:[],filter),[session,items,filter,listReady]);
  return {session,state:session.snapshot(),permission,watching:watching.current};
}
export function GroupMemberBanPanel({model}:{model:ReturnType<typeof useGroupMemberBan>}){
  const {t,renderNotice}=useLocale(),{session,state,permission}=model,[review,setReview]=useState<MemberBanAction|null>(null);
  const check=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntent=useRef<HTMLInputElement>(null),opener=useRef<HTMLButtonElement|null>(null),restore=useRef(false);
  useLayoutEffect(()=>{if(review&&!session.canSubmit({...review,newIntent:true})){restore.current=true;setReview(null);}},[review,state.view,state.busy,permission.scope,permission.accountLabel,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntent.current?.focus();else confirm.current?.focus();}else if(restore.current){restore.current=false;if(opener.current?.isConnected&&!opener.current.disabled)opener.current.focus();else check.current?.focus();}},[review]);
  const cancel=()=>{restore.current=true;setReview(null);},operation=(banned:boolean)=>t(banned?"Ban permanently":"Unban"),meaning=(banned:boolean)=>t(banned?"A permanent ban removes access with no scheduled expiry.":"Unban removes the ban and does not add this person back.");
  return <section className="group-member-ban-panel" aria-label={t("Member ban")} aria-busy={state.busy||state.reading} onKeyDown={event=>{if(review&&event.key==="Escape"){event.preventDefault();event.stopPropagation();cancel();}}}>
    <h3>{t("Member ban")}</h3><p className="group-member-ban-instructions">{t("Select one named ordinary member in All members, or one person in Banned, then check.")}</p>
    {!permission.read&&<p>{t("Member ban changes are unavailable for this account or group.")}</p>}
    {state.draft&&<p>{t("Saved member choice")}: <span dir="auto">{state.draft.label}</span></p>}
    <button ref={check} type="button" disabled={!session.canCheck()||!!review} onClick={()=>void session.check()}>{t("Check")}</button>
    {state.reading&&<p role="status">{t("Checking group and person…")}</p>}{state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    {state.view&&<div><p>{t("Fresh group and person")}</p><p dir="auto">{state.view.title??t("Unknown")}</p><p dir="auto">{state.view.userLabel??t("Unknown")}</p>
      <p>{t(state.view.state==="member"?"Ordinary member":state.view.state==="permanently_banned"?"Permanently banned":"This member state is unavailable for ban changes.")}</p>
      {!state.view.canSet&&<p role="status">{t("Ban changes are unavailable. A known member state does not authorize an action.")}</p>}
      <button type="button" disabled={!session.canReview()||!!review} onClick={event=>{const action=session.review();if(action){opener.current=event.currentTarget;setReview(action);}}}>{t("Review ban change")}</button>
    </div>}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Review member ban change")}><h3>{t("Review member ban change")}</h3>
      <dl><div><dt>{t("Account")}</dt><dd dir="auto">{review.accountLabel}</dd></div><div><dt>{t("Group")}</dt><dd dir="auto" aria-label={t("Reviewed group")}>{review.targetTitle}</dd></div><div><dt>{t("Person")}</dt><dd dir="auto" aria-label={t("Reviewed person")}>{review.userLabel}</dd></div></dl>
      <strong>{operation(review.banned)}</strong><p>{meaning(review.banned)}</p><p>{t("Another administrator may change membership while this action is running.")}</p>
      {session.unknown()&&<label className="group-new-intent"><input ref={newIntent} type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);check.current?.focus();}}>{operation(review.banned)}</button><button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{operation(receipt.operation==="banPermanently")} · {t(receipt.phase==="pending"?"Pending":receipt.phase==="unknown"?"Outcome unknown":receipt.phase==="acknowledged"?"Acknowledged":"Refused")}</strong><p dir="auto">{receipt.accountLabel}</p><p dir="auto">{receipt.targetLabel}</p><p dir="auto">{receipt.userLabel}</p><p>{meaning(receipt.operation==="banPermanently")}</p><p>{renderNotice(receipt.notice)}</p></div>)}</div>
  </section>;
}
