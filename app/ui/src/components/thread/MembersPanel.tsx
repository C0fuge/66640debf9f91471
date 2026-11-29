import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,MemberFilter,MemberPreview,PluginSummary,ThreadKey } from "../../core";
import { memberFilters,memberName,memberPages,watchMembers } from "./members";
import { threadId } from "./shared";
const labels:Record<MemberFilter,string>={all:"All members",admins:"Admins",banned:"Banned",restricted:"Restricted",bots:"Bots"};
const roles:Record<MemberPreview["role"],string>={owner:"Owner",admin:"Admin",member:"Member",restricted:"Restricted",banned:"Banned",left:"Left"};
function joinedAt(value:string|null){
  if(value===null)return null;const number=Number(value),time=new Date(number);
  return Number.isSafeInteger(number)&&!Number.isNaN(time.getTime())?time.toLocaleString():"Time unavailable";
}
function Member({member}:{member:MemberPreview}){
  const fields:[string,string|boolean|null][]=[["Username",member.username],["Rank",member.rank],["Bot",member.isBot],
    ["Contact",member.isContact],["Joined",joinedAt(member.joinedAt)]];
  return <><h3 dir="auto">{memberName(member)}</h3><p>{roles[member.role]}</p>
    <dl>{fields.filter(([,value])=>value!==null).map(([label,value])=><div key={label}><dt>{label}</dt>
      <dd dir="auto">{typeof value==="boolean"?value?"Yes":"No":value}</dd></div>)}</dl></>;
}
export function MembersPanel({client,thread,account,plugin,title,available,close}:{
  client:CoreClient;thread:ThreadKey;account?:AccountSummary|null;plugin?:PluginSummary|null;title:string|null;available:boolean;close:()=>void;
}){
  const session=useMemo(()=>memberPages(client,thread),[client,threadId(thread)]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchMembers>}|null>(null),allowed=useRef(available);
  const dialog=useRef<HTMLDialogElement>(null);const [,render]=useState(0),heading=useId(),filterId=useId();
  const currentWatch=watch.current?.session===session?watch.current.controller:null,watching=currentWatch?.snapshot(),state=session.snapshot();
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{
    const controller=watchMembers(client,thread,session,()=>render(value=>value+1),()=>allowed.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session]);
  const disabled=!available||!watching?.watching||state.busy;
  return <dialog ref={dialog} className="message-action-dialog members-panel" aria-labelledby={heading}
    onCancel={event=>{event.preventDefault();close();}}>
    <h2 id={heading}>Members</h2><p className="thread-secondary" dir="auto">{account?.label||"Selected account"} · {plugin?.name||"Messenger"} · {title||"Group"}</p>
    <p>Members of the whole group or channel.</p>
    <label htmlFor={filterId}>Member filter</label><select id={filterId} value={state.filter} onChange={event=>{
      session.configure(event.target.value as MemberFilter);render(value=>value+1);
    }}>{memberFilters.map(filter=><option key={filter} value={filter}>{labels[filter]}</option>)}</select>
    {!watching?.watching&&!watching?.failed&&<p role="status">Watching account changes…</p>}
    {watching?.failed&&<p role="status">Could not watch account changes. Close and reopen members.</p>}
    {state.busy&&<p role="status">Loading members…</p>}
    {state.notice&&!watching?.failed&&<p role="status">{state.notice}</p>}
    {!state.busy&&state.loaded&&!state.stale&&!state.items.length&&<p>No members were returned.</p>}
    {state.total!==null&&<p>Reported for this filter: {state.total}</p>}
    <ul className="member-preview-list" aria-label="Member previews">{state.items.map(member=><li key={member.userId}><Member member={member}/></li>)}</ul>
    {state.loaded&&!state.stale&&!state.more&&<p>End of member results.</p>}
    {state.capped&&<p>More members may exist. Refresh to start another review.</p>}
    <div className="message-action-buttons"><button type="button" onClick={close}>Close members</button>
      <button type="button" disabled={disabled} onClick={()=>void currentWatch?.read(true)}>Refresh members</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad} onClick={()=>void currentWatch?.read(false)}>Load more members</button>}</div>
  </dialog>;
}
