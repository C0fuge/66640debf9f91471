import { chatNoticeRead } from "../chatNoticeRead";
import type { MouseEvent } from "react";
import { useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,MemberFilter,MemberPreview,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { groupMemberAdminAccess,groupMemberAdminSession,type MemberAdminAction } from "./groupMemberAdmin";
import { adminRightKeys } from "../../core/groupMemberAdmin";
import type { AdminRights } from "../../core";
import { adminRightLabels,adminOperationLabel,baseAdminMeaning,demoteAdminMeaning } from "./adminMeaning";
import "./group-metadata.css";
export function useGroupMemberAdmin({client,row,account,plugin,items,filter,listReady}:{client:CoreClient;row:ChatSummary;account?:AccountSummary|null;plugin?:PluginSummary|null;items:MemberPreview[];filter:MemberFilter;listReady:boolean}){
  const {t}=useLocale(),base=groupMemberAdminAccess(client,account,plugin,row),permission={...base,accountLabel:base.accountLabel==="Selected account"?t("Selected account"):base.accountLabel},access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>groupMemberAdminSession(client,row.thread,()=>({...access.current,read:access.current.read&&watching.current})),[client,row.thread.accountId,row.thread.chatId,row.thread.topicId]);
  const [,render]=useState(0);
  useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;session.activate();const noticeRead=chatNoticeRead(row.thread,()=>session.snapshot().reading,listener=>session.subscribe(listener));const stopState=session.subscribe(()=>render(value=>value+1));
    void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===row.thread.accountId||change.kind==="chatInvalidated"&&change.accountId===row.thread.accountId&&change.chatId===row.thread.chatId))session.invalidate(true);}).then(unsubscribe=>{if(!active){unsubscribe();return;}stop=unsubscribe;watching.current=true;render(value=>value+1);},()=>{if(active)session.invalidate(true);});
    return()=>{active=false;watching.current=false;stop?.();stopState();noticeRead.dispose();session.dispose();};
  },[client,session,row.thread.accountId]);
  useLayoutEffect(()=>session.invalidate(true),[session,permission.read,permission.set,permission.scope,permission.accountLabel]);
  useLayoutEffect(()=>session.setRows(listReady?items:[],filter),[session,items,filter,listReady]);
  return {session,state:session.snapshot(),permission,watching:watching.current};
}
function Privileges({before,after,beforeBase,afterBase,rank}:{before:Readonly<AdminRights>|null;after:Readonly<AdminRights>|null;beforeBase:boolean;afterBase:boolean;rank:string|null}){
 const {t}=useLocale();
 return <><dl className="group-admin-comparison"><div><dt>{t("Privilege")}</dt><dd>{t("Before")} → {t("After")}</dd></div><div><dt>{t("Base administrator access")}</dt><dd>{t(beforeBase?"Yes":"No")} → {t(afterBase?"Yes":"No")}</dd></div>{adminRightKeys.map(key=><div key={key}><dt>{t(adminRightLabels[key])}</dt><dd>{t(before?.[key]?"Yes":"No")} → {t(after?.[key]?"Yes":"No")}</dd></div>)}</dl><p>{t(baseAdminMeaning)}</p><p>{t(rank===null?"Rank absent":"Rank present and preserved")}</p>{rank!==null&&<p className="group-admin-literal" dir="auto" aria-label={t("Retained rank")}>{rank===""?t("Empty rank"):rank}</p>}</>;
}
export function GroupMemberAdminPanel({model}:{model:ReturnType<typeof useGroupMemberAdmin>}){
 const {t,renderNotice}=useLocale(),{session,state,permission}=model,[review,setReview]=useState<MemberAdminAction|null>(null);
 const check=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null),newIntent=useRef<HTMLInputElement>(null),opener=useRef<HTMLButtonElement|null>(null),restore=useRef(false);
 useLayoutEffect(()=>{if(review&&!session.canSubmit({...review,newIntent:true})){restore.current=true;setReview(null);}},[review,state.view,state.busy,state.rights,state.capacityBlocked,permission.scope,permission.accountLabel,session]);
 useLayoutEffect(()=>{if(review){if(confirm.current?.disabled)newIntent.current?.focus();else confirm.current?.focus();}else if(restore.current){restore.current=false;if(opener.current?.isConnected&&!opener.current.disabled)opener.current.focus();else check.current?.focus();}},[review]);
 const cancel=()=>{restore.current=true;setReview(null);};
 const open=(event:MouseEvent<HTMLButtonElement>,operation:MemberAdminAction["operation"])=>{const action=session.review(operation);if(action){opener.current=event.currentTarget;setReview(action);}};
 return <section className="group-member-admin-panel" aria-label={t("Member administrator")} aria-busy={state.busy||state.reading} onKeyDown={event=>{if(review&&event.key==="Escape"){event.preventDefault();event.stopPropagation();cancel();}}}>
  <h3>{t("Member administrator")}</h3><p>{t("Select one named person in All members or Admins, then check.")}</p>
  {!permission.read&&<p>{t("Administrator changes are unavailable for this account or group.")}</p>}
  {state.draft&&<p>{t("Saved member choice")}: <span className="group-admin-literal" dir="auto">{state.draft.label}</span></p>}
  <button ref={check} type="button" disabled={!session.canCheck()||!!review} onClick={()=>void session.check()}>{t("Check")}</button>
  {state.reading&&<p role="status">{t("Checking group and person…")}</p>}{state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
  {state.capacityBlocked&&<p role="status">{t("Group action history is full of pending or unknown attempts. New changes are unavailable in this session.")}</p>}
  {state.view&&<div><p>{t("Fresh group and person")}</p><p className="group-admin-literal" dir="auto">{state.view.title??t("Unknown")}</p><p className="group-admin-literal" dir="auto">{state.view.userLabel??t("Unknown")}</p>
   <p>{t(state.view.state==="member"?"Ordinary member":state.view.state==="admin"?"Admin":"Administrator state unavailable")}</p>
   {!state.view.canSet&&<p role="status">{t("Administrator changes are unavailable. A known role does not authorize an action.")}</p>}
   <p>{t(state.view.rank===null?"Rank absent":"Rank present and preserved")}</p>{state.view.rank!==null&&<p className="group-admin-literal" dir="auto" aria-label={t("Observed rank")}>{state.view.rank===""?t("Empty rank"):state.view.rank}</p>}
   {(state.view.state==="member"||state.view.rights!==null)&&<><p>{t(baseAdminMeaning)}</p><fieldset disabled={!!review||!session.canReview()}><legend>{t("Draft administrator privileges")}</legend>{adminRightKeys.map(key=><div className="group-permission-row" key={key}><label><input type="checkbox" role="switch" checked={state.rights[key]} disabled={!state.view!.grantable?.[key]} onChange={event=>session.setRight(key,event.target.checked)}/><span>{t(adminRightLabels[key])}</span></label></div>)}</fieldset></>}
   <p>{t("Discard the saved privilege draft and use the checked privileges, or no optional privileges for an ordinary member.")}</p>
   <button type="button" disabled={!!review||!session.canReview()} onClick={()=>session.useCurrentPrivileges()}>{t("Use current privileges")}</button>
   {state.view.canSet&&state.view.grantable&&adminRightKeys.some(key=>state.rights[key]&&!state.view!.grantable![key])&&<p role="status">{t("A saved draft exceeds the current allowed privileges. This change cannot be reviewed.")}</p>}
   <button type="button" disabled={!!review||session.review()===null} onClick={event=>open(event,state.view!.state==="member"?"promote":"edit")}>{t("Review administrator change")}</button>
   {state.view.state==="admin"&&<button type="button" disabled={!!review||session.review("demote")===null} onClick={event=>open(event,"demote")}>{t("Review demotion")}</button>}
  </div>}
  {review&&<div className="group-metadata-review" role="group" aria-label={t("Review member administrator change")}><h3>{t("Review member administrator change")}</h3>
   <dl><div><dt>{t("Account")}</dt><dd className="group-admin-literal" dir="auto">{review.accountLabel}</dd></div><div><dt>{t("Group")}</dt><dd className="group-admin-literal" dir="auto" aria-label={t("Reviewed group")}>{review.targetTitle}</dd></div><div><dt>{t("Person")}</dt><dd className="group-admin-literal" dir="auto" aria-label={t("Reviewed person")}>{review.userLabel}</dd></div></dl>
   <strong>{t(adminOperationLabel(review.operation))}</strong><Privileges before={review.before} after={review.after} beforeBase={review.operation!=="promote"} afterBase={review.operation!=="demote"} rank={review.rank}/>
   {review.operation==="demote"&&<p>{t(demoteAdminMeaning)}</p>}<p>{t("Another administrator may change role or privileges while this action is running. Concurrent changes may be overwritten.")}</p>
   {session.unknown()&&<label className="group-new-intent"><input ref={newIntent} type="checkbox" checked={review.newIntent} onChange={event=>setReview(Object.freeze({...review,newIntent:event.target.checked}))}/><span>{t("I reviewed the earlier unknown outcome and want a separate new action.")}</span></label>}
   <button ref={confirm} type="button" disabled={!session.canSubmit(review)} onClick={()=>{const submitted=review;setReview(null);void session.perform(submitted);check.current?.focus();}}>{t(adminOperationLabel(review.operation))}</button><button type="button" onClick={cancel}>{t("Cancel")}</button>
  </div>}
  <div className="group-metadata-receipts" aria-live="polite">{state.receipts.map(receipt=><div key={receipt.id}><strong>{t(adminOperationLabel(receipt.operation))} · {t(receipt.phase==="pending"?"Pending":receipt.phase==="unknown"?"Outcome unknown":receipt.phase==="acknowledged"?"Acknowledged":"Refused")}</strong><p className="group-admin-literal" dir="auto">{receipt.accountLabel}</p><p className="group-admin-literal" dir="auto">{receipt.targetLabel}</p><p className="group-admin-literal" dir="auto">{receipt.userLabel}</p><Privileges before={receipt.before} after={receipt.after} beforeBase={receipt.beforeBaseAccess} afterBase={receipt.afterBaseAccess} rank={receipt.rank}/>{receipt.operation==="demote"&&<p>{t(demoteAdminMeaning)}</p>}<p>{renderNotice(receipt.notice)}</p></div>)}</div>
 </section>;
}
