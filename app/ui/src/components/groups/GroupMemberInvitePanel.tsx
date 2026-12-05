import { chatNoticeRead } from "../chatNoticeRead";
import { useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupMemberInviteAccess,groupMemberInviteSession,inviteHumanLabel,type MemberInviteAction } from "./groupMemberInvite";
import "./group-metadata.css";

// A compact action inside the existing whole-group Members dialog.
export function GroupMemberInvitePanel({client,row,account,plugin}:{client:CoreClient;row:ChatSummary;account?:AccountSummary|null;plugin?:PluginSummary|null}){
  const {t,renderNotice}=useLocale(),base=groupMemberInviteAccess(client,account,plugin,row),permission={...base,accountLabel:inviteHumanLabel(account?.label)?account!.label!:t("Selected account")},access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupMemberInviteSession(client,row.thread,()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0),[filter,setFilter]=useState(""),[review,setReview]=useState<MemberInviteAction|null>(null),[watchFailed,setWatchFailed]=useState(false);
  const chooseButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntent=useRef<HTMLInputElement>(null),opener=useRef<HTMLButtonElement|null>(null),restore=useRef(false),name=useId(),filterId=useId();
  useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);})
      .then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,session,row.thread.accountId]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.invite,permission.scope,permission.accountLabel]);
  const state=session.snapshot();
  useLayoutEffect(()=>{if(review&&!session.canSubmit({...review,newIntent:true})){restore.current=true;setReview(null);}},[review,state.view,state.busy,permission.scope,permission.accountLabel,session]);
  useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntent.current?.focus();else confirm.current?.focus();}else if(restore.current){restore.current=false;if(opener.current?.isConnected&&!opener.current.disabled)opener.current.focus();else chooseButton.current?.focus();}},[review]);
  const cancel=()=>{restore.current=true;setReview(null);};
  const status=(phase:string)=>t(phase==="pending"?"Pending":phase==="unknown"?"Outcome unknown":phase==="acknowledged"?"Acknowledged":"Refused");
  const items=state.choices?.items.filter(item=>`${item.label} ${item.username??""}`.toLocaleLowerCase().includes(filter.toLocaleLowerCase()))??[];
  return <section className="group-member-invite-panel" aria-label={t("Add a group member")} aria-busy={state.busy||state.reading}
    onKeyDown={event=>{if(review&&event.key==="Escape"){event.preventDefault();event.stopPropagation();cancel();}}}>
    <h3>{t("Add a group member")}</h3>
    <button ref={chooseButton} type="button" disabled={!permission.read||!watching.current||state.busy||!!review} onClick={()=>{setFilter("");void session.read();}}>{t("Choose contact")}</button>
    {!permission.read&&<p>{t("Adding a contact is unavailable for this account or group.")}</p>}
    {watchFailed&&<p role="status">{t("Could not watch member additions. Reopen members.")}</p>}
    {state.reading&&<p role="status">{t("Checking contacts or membership…")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
    {state.draft&&<p>{t("Saved contact choice")}: <span dir="auto">{state.draft.label}</span></p>}
    {state.choices&&<fieldset disabled={state.busy||!!review||!state.choices.choiceContext}><legend>{t("Choose one existing contact")}</legend>
      <label htmlFor={filterId}>{t("Filter contacts by name")}</label><input id={filterId} type="search" value={filter} maxLength={256} onChange={event=>setFilter(event.target.value)}/>
      <ul className="group-invite-choices" aria-label={t("Contact choices")}>{items.map(item=><li key={item.userId}><label><input type="radio" name={name} checked={state.selected===item.userId} onChange={()=>session.choose(item.userId)}/><span><strong dir="auto">{item.label}</strong>{item.username!==null&&<small dir="auto">@{item.username}</small>}</span></label></li>)}</ul>
      {!items.length&&<p>{t("No eligible contacts match this list.")}</p>}
      <button type="button" disabled={!session.canCheck()} onClick={()=>void session.check()}>{t("Check")}</button>
    </fieldset>}
    {state.view&&<div className="group-invite-observed"><p>{t("Fresh group and person")}</p><p dir="auto">{state.view.title??t("Unknown")}</p><p dir="auto">{state.view.userLabel??t("Unknown")}</p>
      {state.view.eligibility==="eligible"&&!state.view.canInvite&&<p role="status">{t("Group and person were checked. Adding is unavailable in this session. Choose and check again before reviewing an addition.")}</p>}
      {state.view.eligibility==="already_member"&&<p role="status">{t("This person is already a member. No addition is available.")}</p>}
      {state.view.eligibility==="unavailable"&&<p role="status">{t("This person cannot be added through this action.")}</p>}
      <button type="button" disabled={!session.canReview()||!!review} onClick={event=>{const action=session.review();if(action){opener.current=event.currentTarget;setReview(action);}}}>{t("Review addition")}</button>
    </div>}
    {review&&<div className="group-metadata-review" role="group" aria-label={t("Review member addition")}>
      <h3>{t("Review member addition")}</h3><dl><div><dt>{t("Account")}</dt><dd dir="auto">{review.accountLabel}</dd></div><div><dt>{t("Group")}</dt><dd dir="auto" aria-label={t("Reviewed group")}>{review.targetTitle}</dd></div><div><dt>{t("Person")}</dt><dd dir="auto" aria-label={t("Reviewed person")}>{review.userLabel}</dd></div></dl>
      <p>{t("Add this one person as an ordinary member of the whole group.")}</p>
      {review.kind==="basicGroup"&&<p>{t("No old messages are forwarded to this person.")}</p>}
      <p>{t("The group's existing history policy is unchanged. Telegram privacy may prevent adding this person.")}</p>
      <p>{t("Another administrator may change membership while this action is running.")}</p>
      {session.unknown()&&<label className="group-new-intent"><input ref={newIntent} type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
      <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);chooseButton.current?.focus();}}>{t("Add this person")}</button><button type="button" onClick={cancel}>{t("Cancel")}</button>
    </div>}
    <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t("Member addition")} · {status(receipt.phase)}</strong><p dir="auto">{receipt.accountLabel}</p><p dir="auto">{receipt.targetLabel}</p><p dir="auto">{receipt.userLabel}</p><p>{renderNotice(receipt.notice)}</p></div>)}</div>
  </section>;
}
