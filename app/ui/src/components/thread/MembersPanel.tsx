import { GroupMemberAdminPanel,useGroupMemberAdmin } from "../groups/GroupMemberAdminPanel";
import { selectableAdminMember } from "../groups/groupMemberAdmin";
import { GroupMemberBanPanel,useGroupMemberBan } from "../groups/GroupMemberBanPanel";
import { selectableBanMember } from "../groups/groupMemberBan";
import { useLocale } from "../../i18n";
import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,ChatSummary,CoreClient,MemberFilter,MemberPreview,PluginSummary,ThreadKey } from "../../core";
import { memberFilters,memberName,memberPages,watchMembers } from "./members";
import { GroupMemberInvitePanel } from "../groups/GroupMemberInvitePanel";
import { chatSettingsWork } from "../chatSettingsWork";
import { threadId } from "./shared";
const labels:Record<MemberFilter,string>={all:"All members",admins:"Admins",banned:"Banned",restricted:"Restricted",bots:"Bots"};
const roles:Record<MemberPreview["role"],string>={owner:"Owner",admin:"Admin",member:"Member",restricted:"Restricted",banned:"Banned",left:"Left"};
function joinedAt(value:string|null, format: (date: Date) => string, unknown: string){
  if(value===null)return null;const number=Number(value),time=new Date(number);
  return Number.isSafeInteger(number)&&!Number.isNaN(time.getTime())?format(time):unknown;
}
function Member({member}:{member:MemberPreview}){
  const { t, renderNotice, formatDate } = useLocale();
  const fields:[string,string|boolean|null][]=[["Username",member.username],["Rank",member.rank],["Bot",member.isBot],
    ["Contact",member.isContact],["Joined",joinedAt(member.joinedAt, date => formatDate(date, { dateStyle: "medium", timeStyle: "short" }), t("Time unavailable"))]];
  return <><h3 dir="auto">{memberName(member, t("Name unavailable"))}</h3><p>{renderNotice(roles[member.role])}</p>
    <dl>{fields.filter(([,value])=>value!==null).map(([label,value])=><div key={label}><dt>{renderNotice(label)}</dt>
      <dd dir="auto">{typeof value==="boolean"?value?t("Yes"):t("No"):value}</dd></div>)}</dl></>;
}
export function MembersPanel({client,thread,account,plugin,row,title,available,close}:{
  client:CoreClient;row:ChatSummary;thread:ThreadKey;account?:AccountSummary|null;plugin?:PluginSummary|null;title:string|null;available:boolean;close:()=>void;
}){
  const { t, renderNotice, formatNumber } = useLocale();
  const session=useMemo(()=>memberPages(client,thread),[client,threadId(thread)]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchMembers>}|null>(null),allowed=useRef(available);
  const dialog=useRef<HTMLDialogElement>(null);const [,render]=useState(0),heading=useId(),filterId=useId();
  const currentWatch=watch.current?.session===session?watch.current.controller:null,watching=currentWatch?.snapshot(),state=session.snapshot();
  const ban=useGroupMemberBan({client,row,account,plugin,items:state.items,filter:state.filter,listReady:available&&!!watching?.watching&&state.loaded&&!state.stale&&!state.busy});
  const admin=useGroupMemberAdmin({client,row,account,plugin,items:state.items,filter:state.filter,listReady:available&&!!watching?.watching&&state.loaded&&!state.stale&&!state.busy});
  const selectionName=useId();
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{
    const controller=watchMembers(client,thread,session,()=>render(value=>value+1),()=>allowed.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session]);
  useEffect(()=>chatSettingsWork(client).subscribe(accountId=>{if(accountId===thread.accountId)render(value=>value+1);}),[client,thread.accountId]);
  const work=chatSettingsWork(client),disabled=work.busy(thread.accountId)||!available||!watching?.watching||state.busy;
  // Changing filters revokes a late list read; other account work still blocks navigation.
  const filterDisabled=work.busyExcept(thread.accountId,session)||!available||!watching?.watching;
  return <dialog ref={dialog} className="message-action-dialog members-panel" aria-labelledby={heading}
    onKeyDown={event=>{
      if(event.defaultPrevented||event.key!=="Tab"||event.altKey||event.ctrlKey||event.metaKey)return;
      // Native modality keeps the background inert; cycle the endpoints here so
      // sequential navigation stays in Members rather than visiting browser chrome.
      const controls=Array.from(event.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled)'))
        .filter(element=>element.tabIndex>=0&&element.getClientRects().length>0&&!element.closest('fieldset:disabled')),first=controls[0],last=controls.at(-1);
      if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}
      else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
    }}
    onCancel={event=>{event.preventDefault();close();}}>
    <h2 id={heading}>{t("Members")}</h2><p className="thread-secondary" dir="auto">{account?.label||t("Selected account")} · {plugin?.name||t("Messenger")} · {title||t("Group")}</p>
    <p>{t("Members of the whole group or channel.")}</p>
    <GroupMemberInvitePanel client={client} row={row} account={account} plugin={plugin}/>
    <label htmlFor={filterId}>{t("Member filter")}</label><select id={filterId} disabled={filterDisabled} value={state.filter} onChange={event=>{
      session.configure(event.target.value as MemberFilter);render(value=>value+1);
    }}>{memberFilters.map(filter=><option key={filter} value={filter}>{renderNotice(labels[filter])}</option>)}</select>
    {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen members.")}</p>}
    {state.busy&&<p role="status">{t("Loading members…")}</p>}
    {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
    {!state.busy&&state.loaded&&!state.stale&&!state.items.length&&<p>{t("No members were returned.")}</p>}
    {state.total!==null&&<p>{t("Reported for this filter: {count}", { count: formatNumber(BigInt(state.total)) })}</p>}
    <ul className="member-preview-list" aria-label={t("Member previews")}>{state.items.map(member=><li key={member.userId}>{(selectableBanMember(member,state.filter)||admin.permission.read&&selectableAdminMember(member,state.filter))&&<label className={`group-member-ban-choice${admin.permission.read&&selectableAdminMember(member,state.filter)?" group-member-admin-choice":""}`}><input type="radio" name={selectionName} aria-label={`${t("Select member")}: ${memberName(member)}`} disabled={disabled||(!ban.permission.read&&!admin.permission.read)} checked={(admin.permission.read&&selectableAdminMember(member,state.filter)?admin.state.selected:ban.state.selected)===member.userId} onChange={()=>{ban.session.clearSelection();admin.session.clearSelection();ban.session.choose(member.userId);admin.session.choose(member.userId);}}/><span>{t("Select member")}</span></label>}<Member member={member}/></li>)}</ul>
    <GroupMemberBanPanel model={ban}/>
    {admin.permission.read&&<GroupMemberAdminPanel model={admin}/>}
    {state.loaded&&!state.stale&&!state.more&&<p>{t("End of member results.")}</p>}
    {state.capped&&<p>{t("More members may exist. Refresh to start another review.")}</p>}
    <div className="message-action-buttons"><button type="button" onClick={close}>{t("Close members")}</button>
      <button type="button" disabled={disabled} onClick={()=>void work.run(thread.accountId,async()=>{await currentWatch?.read(true);},session).catch(()=>{})}>{t("Refresh members")}</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad} onClick={()=>void currentWatch?.read(false)}>{t("Load more members")}</button>}</div>
  </dialog>;
}
