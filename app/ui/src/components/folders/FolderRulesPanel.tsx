import { useId,useLayoutEffect,useRef,useState } from "react";
import type { AccountSummary,CoreClient,FolderRuleKind,FolderRules,FolderSummary,PluginSummary } from "../../core";
import { folderRuleCandidate,folderRuleKinds,folderRulesSupported } from "../../core/folderRules";
import { useLocale,type MessageKey } from "../../i18n";
import { AccountDialog } from "../accounts/AccountDialog";
import { folderRulesEditor } from "./folderRules";
import "./folder-rules.css";
export const folderRulesAvailable=(account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined)=>account?.enabled===true&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&folderRulesSupported(plugin);
const categoryLabels:Record<FolderRuleKind,MessageKey>={contacts:"Contacts",non_contacts:"Non-contacts",groups:"Groups",channels:"Channels",bots:"Bots"};
const stateLabels={excludeMuted:"Exclude muted chats",excludeRead:"Exclude read chats",excludeArchived:"Exclude archived chats"} satisfies Record<string,MessageKey>;
export function FolderRulesPanel({client,account,candidates,available,close}:{client:CoreClient;account:AccountSummary;candidates:FolderSummary[];available:boolean;close:()=>void}){
 const {t}=useLocale(),selectId=useId();const [,render]=useState(0),[selected,setSelected]=useState("");
 const [session]=useState(()=>folderRulesEditor(client,account.accountId)),state=session.snapshot();
 const readButton=useRef<HTMLButtonElement>(null),reviewButton=useRef<HTMLButtonElement>(null),cancel=useRef<HTMLButtonElement>(null),wasReview=useRef(false);
 const choices=candidates.filter(folderRuleCandidate),selectedAvailable=choices.some(f=>f.folderId===selected);
 useLayoutEffect(()=>{session.attach();const stop=session.ledger.subscribe(()=>render(v=>v+1));return()=>{stop();session.dispose();};},[session]);
 useLayoutEffect(()=>{if(!available)session.invalidate();},[session,available]);
 useLayoutEffect(()=>{if(selected&&!selectedAvailable)session.invalidate();},[session,selected,selectedAvailable]);
 useLayoutEffect(()=>{if(state.review)cancel.current?.focus();else if(wasReview.current)(reviewButton.current??readButton.current)?.focus();wasReview.current=!!state.review;},[!!state.review]);
 const summary=(before:FolderRules,after:FolderRules)=>{
  const rows:{key:string;label:MessageKey;before:boolean;after:boolean}[]=[];
  for(const kind of folderRuleKinds){const old=before.includeKinds.includes(kind),next=after.includeKinds.includes(kind);if(old!==next)rows.push({key:kind,label:categoryLabels[kind],before:old,after:next});}
  for(const key of ["excludeMuted","excludeRead","excludeArchived"] as const)if(before[key]!==after[key])rows.push({key,label:stateLabels[key],before:before[key],after:after[key]});
  return <ul className="folder-rules-diff">{rows.map(row=><li key={row.key}><strong>{t(row.label)}</strong><span>{t("Before")}: {t(row.before?"Rule on":"Rule off")} → {t("After")}: {t(row.after?"Rule on":"Rule off")}</span></li>)}</ul>;
 };
 return <AccountDialog title={t("Edit Telegram folder rules")} subtitle={account.label||account.accountId} close={close}>
  <section className="folder-rules" onKeyDown={event=>{if(event.key==="Enter")event.preventDefault();if(event.key==="Escape"&&state.review){event.preventDefault();event.stopPropagation();session.cancel();}}}>
   <p>{t("Explicit included, excluded and pinned chats stay as observed. Telegram evaluates dynamic membership; the saved chat list is partial.")}</p>
   <p>{t("Another client may change the folder during this action. Applying the original definition can overwrite those concurrent changes.")}</p>
   {!state.review&&<>
    <label htmlFor={selectId}>{t("Telegram folder")}</label><select id={selectId} value={selected} disabled={!available||state.busy} onChange={event=>{session.invalidate();setSelected(event.target.value);}}><option value="">{t("Choose a Telegram folder")}</option>{choices.map(folder=><option key={folder.folderId} value={folder.folderId}>{folder.title||t("Unnamed folder")}</option>)}</select>
    {!choices.length&&<p>{t("No supported saved folder candidates. Refresh folders explicitly to discover them.")}</p>}
    <button ref={readButton} type="button" disabled={!available||!selectedAvailable||!session.ledger.ready||state.busy} onClick={()=>void session.read(selected)}>{t("Read original folder rules")}</button>
    {state.busy&&<p role="status">{t("Reading original folder rules…")}</p>}
    {state.view&&!state.view.canEdit&&<p role="status">{t("This folder has no supported editable rules.")}</p>}
    {state.view?.canEdit&&state.draft&&<div className="folder-rules-draft">
     <h3 dir="auto">{state.view.folderTitle}</h3>
     <fieldset disabled={!available||state.stale||state.busy}><legend>{t("Include chat categories")}</legend>{folderRuleKinds.map(kind=><label key={kind}><input type="checkbox" checked={state.draft!.includeKinds.includes(kind)} onChange={event=>session.category(kind,event.target.checked)}/><span>{t(categoryLabels[kind])}</span></label>)}</fieldset>
     <fieldset disabled={!available||state.stale||state.busy}><legend>{t("Exclude chat states")}</legend>{(["excludeMuted","excludeRead","excludeArchived"] as const).map(key=><label key={key}><input type="checkbox" checked={state.draft![key]} onChange={event=>session.state(key,event.target.checked)}/><span>{t(stateLabels[key])}</span></label>)}</fieldset>
     {!session.expressionValid()&&<p role="status">{t("These rules would be empty or equivalent to the main list. Choose another combination.")}</p>}
     <button ref={reviewButton} type="button" disabled={!available||!session.canReview()} onClick={()=>session.freeze()}>{t("Review rule changes")}</button>
    </div>}
   </>}
   {state.review&&<div className="folder-rules-review" role="group" aria-label={t("Review rule changes")}>
    <p dir="auto">{state.review.view.accountLabel}</p><h3 dir="auto">{state.review.view.folderTitle}</h3>
    {summary(state.review.view.rules!,state.review.proposed)}
    <div className="folder-rules-actions"><button ref={cancel} type="button" onClick={()=>session.cancel()}>{t("Cancel review")}</button><button type="button" disabled={!available||!session.canReview()} onClick={()=>void session.apply()}>{t("Apply these rules")}</button></div>
   </div>}
   {state.notice&&<p role="status">{t(state.notice==="Read the original folder rules again."?"Read the original folder rules again.":"Could not read the original folder rules.")}</p>}
   <div className="folder-rules-receipts">{session.ledger.receipts.filter(r=>r.accountId===account.accountId).map(receipt=><article key={receipt.id}>
    <p dir="auto">{receipt.accountLabel}</p><h3 dir="auto">{receipt.folderTitle}</h3><h4>{t("Submitted rule changes")}</h4>{summary(receipt.before,receipt.proposed)}
    <p role="status">{t(receipt.status==="pending"?"Telegram folder rules are pending.":receipt.status==="acknowledged"?"Telegram acknowledged these rules":"The folder rules outcome is unknown. This attempt cannot be retried.")}</p>
    <button type="button" disabled={receipt.checking||receipt.attempt===null} onClick={()=>void session.ledger.check(receipt)}>{t("Check folder rules attempt")}</button>
   </article>)}</div>
  </section>
 </AccountDialog>;
}
