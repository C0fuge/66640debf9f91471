import { useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,FolderRuleKind,MaxFolderRules,MaxRuleFolder,PluginSummary } from "../../core";
import { folderRuleKinds } from "../../core/folderRules";
import { useLocale,type MessageKey } from "../../i18n";
import { folderQuery } from "./folderReads";
import { manualFolderAccess,manualFolderSession,manualFolderTitle,type FolderAction } from "./manualFolders";

type Selection=Record<string,{title:string;context:string|null}>;
type MaxRulesAction=Extract<FolderAction,{kind:"rules"}>;
const categoryLabels:Record<FolderRuleKind,MessageKey>={contacts:"Contacts",non_contacts:"Non-contacts",groups:"Groups",channels:"Channels",bots:"Bots"};
const stateLabels={excludeMuted:"Only chats with sound",excludeRead:"Only unread chats"} satisfies Record<string,MessageKey>;
const stateKeys=["excludeMuted","excludeRead"] as const;
function MaxFolderFilters({folders,disabled,eligible,start}:{folders:MaxRuleFolder[];disabled:boolean;eligible:(action:MaxRulesAction)=>boolean;start:(action:MaxRulesAction,button:HTMLButtonElement)=>void}){
  const {t}=useLocale(),selectId=useId(),[selected,select]=useState(""),[draft,setDraft]=useState<MaxFolderRules|null>(null);
  const folder=folders.find(folder=>folder.folderId===selected),rules=draft??folder?.rules;
  const action:MaxRulesAction|null=folder&&rules?{kind:"rules",folderId:folder.folderId,rules}:null;
  return <fieldset disabled={disabled}><legend>{t("MAX folder filters")}</legend>
    <label htmlFor={selectId}>{t("MAX folder")}</label><select id={selectId} value={selected} onChange={event=>{select(event.target.value);setDraft(null);}}>
      <option value="">{t("Choose a MAX folder")}</option>{folders.map(row=><option key={row.folderId} value={row.folderId}>{row.title||t("Unnamed folder")}</option>)}
    </select>
    {!folders.length&&<p>{t("This folder has no supported editable rules.")}</p>}
    {rules&&action&&<>
      <div className="max-folder-filter-options" role="group" aria-label={t("Include chat categories")}>{folderRuleKinds.map(kind=><label key={kind}>
        <input type="checkbox" checked={rules.includeKinds.includes(kind)} onChange={event=>{
          const enabled=event.target.checked;
          setDraft({...rules,includeKinds:folderRuleKinds.filter(entry=>entry===kind?enabled:rules.includeKinds.includes(entry))});
        }}/>{t(categoryLabels[kind])}</label>)}</div>
      <div className="max-folder-filter-options" role="group" aria-label={t("Filter chat states")}>{stateKeys.map(key=><label key={key}>
        <input type="checkbox" checked={rules[key]} onChange={event=>setDraft({...rules,[key]:event.target.checked})}/>{t(stateLabels[key])}</label>)}</div>
      <button type="button" disabled={!eligible(action)} onClick={event=>start(action,event.currentTarget)}>{t("Review rule changes")}</button>
    </>}
  </fieldset>;
}

export function ManualFoldersPanel({client,account,plugin,close}:{client:CoreClient;account:AccountSummary;plugin:PluginSummary;close:()=>void}){
  const {t,renderNotice,formatNumber}=useLocale(),root=useRef<HTMLElement>(null),closeButton=useRef<HTMLButtonElement>(null),confirm=useRef<HTMLButtonElement>(null);
  const folderSelectId=useId();
  const permission=manualFolderAccess(client,account,plugin),access=useRef(permission),watching=useRef(false);access.current=permission;
  const session=useMemo(()=>manualFolderSession(client,account.accountId,()=>({...access.current,read:access.current.read&&watching.current})),[client,account.accountId]);
  const [,render]=useState(0),[watchFailed,setWatchFailed]=useState(false),[query,setQuery]=useState(""),[memberQuery,setMemberQuery]=useState("");
  const [selected,setSelected]=useState(""),[createTitle,setCreateTitle]=useState(""),[rename,setRename]=useState<Record<string,string>>({});
  const [add,setAdd]=useState<Selection>({}),[remove,setRemove]=useState<Selection>({}),[review,setReview]=useState<FolderAction|null>(null);
  const reviewOpener=useRef<HTMLButtonElement|null>(null),restoreReview=useRef(false);
  useLayoutEffect(()=>{
    let active=true;session.activate();const unsubscribe=session.subscribe(()=>render(value=>value+1));closeButton.current?.focus();
    let stop:(()=>void)|undefined;
    void client.subscribe(change=>{
      if(!active)return;
      if(change.kind==="folderRulesInvalidated"&&change.accountId===account.accountId)session.folderRulesNotice();
      else if(change.kind==="folders"&&change.accountId===account.accountId)session.invalidate();
      else if(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===account.accountId)session.invalidate(true);
    }).then(unwatch=>{if(!active){unwatch();return;}stop=unwatch;watching.current=true;render(value=>value+1);},()=>{if(active){setWatchFailed(true);session.invalidate(true);}});
    return()=>{active=false;watching.current=false;stop?.();unsubscribe();session.dispose();};
  },[client,account.accountId,session]);
  useLayoutEffect(()=>{session.invalidate(true);setReview(null);},[session,permission.read,permission.create,permission.rename,permission.delete,permission.delta,permission.rules]);
  const state=session.snapshot(),view=state.view,folder=view?.manualFolders.find(folder=>folder.folderId===selected);
  const fresh=!state.stale&&!!view?.context&&!state.busy&&watching.current&&permission.read;
  const addIds=Object.keys(add),removeIds=Object.keys(remove),oldAdd=addIds.some(id=>add[id].context!==view?.context||!view?.choices.some(choice=>choice.choiceId===id)),oldRemove=removeIds.some(id=>remove[id].context!==view?.context||!folder?.members.some(member=>member.memberId===id&&!member.excluded));
  const staleSelections=oldAdd||oldRemove;
  useLayoutEffect(()=>{if(review&&(!fresh||!session.eligible(review))){setReview(null);restoreReview.current=true;}},[review,fresh,view,session]);
  useLayoutEffect(()=>{if(review)confirm.current?.focus();else if(restoreReview.current){restoreReview.current=false;if(reviewOpener.current?.isConnected&&!reviewOpener.current.disabled)reviewOpener.current.focus();else closeButton.current?.focus();}},[review]);
  const cancel=()=>{restoreReview.current=true;setReview(null);};
  function start(action:FolderAction,opener:HTMLButtonElement){if(session.eligible(action)&&(action.kind==="create"?!oldAdd:action.kind==="delta"?!staleSelections:true)){reviewOpener.current=opener;setReview(action);}}
  function toggle(set:(value:Selection|((old:Selection)=>Selection))=>void,id:string,title:string,checked:boolean){set(old=>{const next={...old};if(checked)next[id]={title,context:view?.context??null};else delete next[id];return next;});setReview(null);}
  const create:FolderAction={kind:"create",title:createTitle,chatChoiceIds:addIds};
  const delta:FolderAction={kind:"delta",folderId:selected,addChoiceIds:addIds,removeMemberIds:removeIds};
  const renaming:FolderAction={kind:"rename",folderId:selected,title:rename[selected]??folder?.title??""};
  const deleting:FolderAction={kind:"delete",folderId:selected};
  const unavailable=t("Unavailable chat"),matches=(title:string|null)=>!memberQuery.trim()||(title??unavailable).toLocaleLowerCase().includes(memberQuery.trim().toLocaleLowerCase());
  const visibleMembers=folder?.members.filter(member=>matches(member.title))??[];
  const reviewedMaxFolder=review?.kind==="rules"?view?.maxRuleFolders?.find(folder=>folder.folderId===review.folderId):undefined;
  const statusLabel=(phase:string)=>phase==="pending"?t("Pending"):phase==="unknown"?t("Outcome unknown"):phase==="acknowledged"?t("Acknowledged"):t("Refused");
  const max=account.pluginId==="max",heading=t(max?"Manage MAX folders":"Manage manual folders");
  return <section ref={root} className="manual-folders-panel" role="dialog" aria-modal="true" aria-label={heading}
    onKeyDown={event=>{
      if(event.key==="Escape"){event.stopPropagation();if(review)cancel();else close();}
      if(event.key==="Tab"){
        const controls=Array.from(root.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),[tabindex="0"]')??[]).filter(element=>element.getClientRects().length>0);
        const first=controls[0],last=controls.at(-1);if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
      }
    }}>
    <header><h2>{heading}</h2><button ref={closeButton} type="button" onClick={close}>{t("Close")}</button></header>
    <p>{t(max?"Read the current MAX folders before editing.":"Read a fresh manual folder view explicitly. Cached tabs and their order remain read-only.")}</p>
    <p>{t("Other clients can change folders during an action. Creation cannot reserve an ID or prevent a concurrent overwrite.")}</p>
    <div className="manual-folder-read">
      <label>{t("Search saved chat choices")}<input type="search" value={query} onChange={event=>setQuery(event.target.value)} /></label>
      <button type="button" disabled={!permission.read||!watching.current||state.busy||!folderQuery(query)} onClick={()=>{setReview(null);void session.read(query);}}>{t(max?"Read MAX folders":"Read / Refresh manual folders")}</button>
    </div>
    {watchFailed&&<p role="status">{t("Could not watch folder changes. Reopen this account view.")}</p>}
    {state.readBusy&&<p role="status">{t("Reading folder definitions from the messenger…")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.capacityBlocked&&<p role="status">{t("Folder action history is full of pending or unknown attempts. New folder actions are unavailable in this session.")}</p>}
    {view&&state.stale&&<p role="status">{t("This management view is stale. Read again before editing.")}</p>}
    <div className="manual-folder-receipts" aria-live="polite">{state.receipts.map((receipt,index)=><div key={index}><strong>{receipt.title||t("Unnamed folder")}</strong> · {statusLabel(receipt.phase)}<p>{renderNotice(receipt.notice)}</p></div>)}</div>
    {view&&<>
      {permission.rules&&view.maxRuleFolders&&<MaxFolderFilters key={view.context??"no-context"} folders={view.maxRuleFolders} disabled={!fresh||!!review} eligible={session.eligible} start={start}/>}
      <p>{t("Choices match the last explicit search: {query}",{query:view.query||t("All saved chats")})}</p>
      {query!==view.query&&<p>{t("Search text changed. Read again to search these choices.")}</p>}
      <p>{t("Saved chat choices are bounded; they are not the full folder membership.")}</p>
      {view.choicesTruncated&&<p>{t("Only a bounded set of saved chat choices is shown. Narrow your search.")}</p>}
      <fieldset disabled={!fresh||!!review}><legend>{t("Choose chats to add")}</legend>
        <ul className="manual-folder-rows">{view.choices.map(choice=><li key={choice.choiceId}><label><input type="checkbox" checked={!!add[choice.choiceId]&&add[choice.choiceId].context===view.context} onChange={event=>toggle(setAdd,choice.choiceId,choice.title??unavailable,event.target.checked)}/><span>{choice.title??unavailable}</span></label></li>)}</ul>
        {!view.choices.length&&<p>{t("No matching saved chat choices.")}</p>}
      </fieldset>
      {(addIds.length>0||removeIds.length>0)&&<div className="manual-folder-drafts"><strong>{t("Selected changes")}</strong>
        {addIds.map(id=><label key={id}><input type="checkbox" checked disabled={!!review||state.busy} onChange={()=>toggle(setAdd,id,add[id].title,false)}/><span>{t("Add")} · {add[id].title}{(add[id].context!==view.context||!view.choices.some(choice=>choice.choiceId===id))&&` · ${t("Reselect from the fresh view")}`}</span></label>)}
        {removeIds.map(id=><label key={id}><input type="checkbox" checked disabled={!!review||state.busy} onChange={()=>toggle(setRemove,id,remove[id].title,false)}/><span>{t("Remove")} · {remove[id].title}{(remove[id].context!==view.context||!folder?.members.some(member=>member.memberId===id))&&` · ${t("Reselect from the fresh view")}`}</span></label>)}
        {staleSelections&&<p>{t("Previous selections are drafts only. Clear them and explicitly reselect from the fresh view.")}</p>}
      </div>}
      <fieldset disabled={!fresh||!!review}><legend>{t("Create manual folder")}</legend>
        <label>{t("New folder title")}<input value={createTitle} maxLength={12} onChange={event=>setCreateTitle(event.target.value)}/></label>
        <p>{t("Titles use plain text, up to 12 UTF-16 units.")}</p>
        <button type="button" disabled={oldAdd||!session.eligible(create)} onClick={event=>start(create,event.currentTarget)}>{t("Review folder creation")}</button>
      </fieldset>
      <label htmlFor={folderSelectId}>{t("Manual folder")}</label><select id={folderSelectId} value={selected} disabled={state.busy||!!review} onChange={event=>{setSelected(event.target.value);setRemove({});setMemberQuery("");setReview(null);}}><option value="">{t("Choose a manual folder")}</option>{view.manualFolders.map(folder=><option key={folder.folderId} value={folder.folderId}>{folder.title||t("Unnamed folder")}</option>)}</select>
      {!view.manualFolders.length&&<p>{t("No editable manual folders in this view.")}</p>}
      {folder&&<>
        <p>{t("Complete explicit members: {count}",{count:formatNumber(folder.members.length)})}</p>
        <label>{t("Filter displayed members")}<input type="search" value={memberQuery} onChange={event=>setMemberQuery(event.target.value)}/></label>
        <p>{t("Filtering members preserves selected removals. Excluded references are read-only; untouched pins and unavailable members are preserved.")}</p>
        <fieldset disabled={!fresh||!permission.delta||!folder.canSetChats||!!review}><legend>{t("Choose explicit members to remove")}</legend>
          <ul className="manual-folder-rows">{visibleMembers.map(member=><li key={member.memberId}><label><input type="checkbox" checked={!!remove[member.memberId]&&remove[member.memberId].context===view.context} disabled={member.excluded} onChange={event=>toggle(setRemove,member.memberId,member.title??unavailable,event.target.checked)}/><span>{member.title??unavailable}{member.pinned&&` · ${t("Pinned")}`}{member.excluded&&` · ${t("Excluded (read-only)")}`}</span></label></li>)}</ul>
          {!visibleMembers.length&&<p>{t("No matching displayed members.")}</p>}
        </fieldset>
        <button type="button" disabled={!!review||staleSelections||!session.eligible(delta)} onClick={event=>start(delta,event.currentTarget)}>{t("Review membership changes")}</button>
        <fieldset disabled={!fresh||!!review}><legend>{t("Rename manual folder")}</legend><label>{t("Folder title")}<input maxLength={12} value={rename[selected]??folder.title} onChange={event=>setRename(old=>({...old,[selected]:event.target.value}))}/></label>
          <p>{t("Renaming uses plain text and clears the title formatting only.")}</p>
          <button type="button" disabled={!manualFolderTitle(renaming.title)||!session.eligible(renaming)} onClick={event=>start(renaming,event.currentTarget)}>{t("Review folder rename")}</button>
        </fieldset>
        <button type="button" disabled={!!review||!session.eligible(deleting)} onClick={event=>start(deleting,event.currentTarget)}>{t("Review folder deletion")}</button>
      </>}
      {review&&<div className="manual-folder-review" role="group" aria-label={t("Review folder action")}>
        <h3>{t("Review folder action")}</h3>
        <p>{review.kind==="create"?t("Create manual folder"):review.kind==="rename"?t("Rename manual folder"):review.kind==="delete"?t("Delete manual folder"):review.kind==="rules"?t("MAX folder filters"):t("Apply membership delta")}: {review.kind==="create"||review.kind==="rename"?review.title:review.kind==="rules"?reviewedMaxFolder?.title:folder?.title}</p>
        {review.kind==="rules"&&reviewedMaxFolder?<ul>
          {folderRuleKinds.filter(kind=>review.rules.includeKinds.includes(kind)!==reviewedMaxFolder.rules.includeKinds.includes(kind)).map(kind=><li key={kind}>{t(categoryLabels[kind])} · {t(review.rules.includeKinds.includes(kind)?"Rule on":"Rule off")}</li>)}
          {stateKeys.filter(key=>review.rules[key]!==reviewedMaxFolder.rules[key]).map(key=><li key={key}>{t(stateLabels[key])} · {t(review.rules[key]?"Rule on":"Rule off")}</li>)}
        </ul>:review.kind==="delete"?<p>{t("Delete this folder only. Its chats and history remain.")}</p>:review.kind==="create"||review.kind==="delta"?<><strong>{t("Add")}</strong><ul>{(review.kind==="create"?review.chatChoiceIds:review.addChoiceIds).map(id=><li key={id}>{add[id].title}</li>)}</ul>{review.kind==="delta"&&<><strong>{t("Remove")}</strong><ul>{review.removeMemberIds.map(id=><li key={id}>{remove[id].title}</li>)}</ul></>}</>:review.kind==="rename"&&<p>{t("Renaming uses plain text and clears the title formatting only.")}</p>}
        <button ref={confirm} type="button" disabled={!session.eligible(review)} onClick={()=>{const action=review;setReview(null);void session.perform(action);closeButton.current?.focus();}}>{t("Confirm folder action")}</button>
        <button type="button" onClick={cancel}>{t("Cancel")}</button>
      </div>}
    </>}
  </section>;
}
