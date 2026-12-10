import { ProfilePhotoSection,type ProfilePhotoHandle } from "./ProfilePhotoSection";
import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,LookupContact,PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { ContactActions } from "./ContactActions";
import { PersonCategoryEditor } from "../relationships/PersonCategoryEditor";
import { contactLookup,watchLookup } from "./contactLookup";
import { profileAvailable } from "./ProfileCard";
import { userWork } from "./userControls";
import { BotCommandsBox } from "../thread/BotCommandsBox";
import { discoveryProof } from "../thread/discoveryReads";
import "./profile.css";
export function lookupAvailable(account:AccountSummary,plugin:PluginSummary,mode:"username"|"phone"){
  return profileAvailable(account,plugin,mode==="username"?"lookup.username":"lookup.phone");
}
function ContactFacts({contact}:{contact:LookupContact}){
  const {t}=useLocale();const fields=[
    ["First name",contact.firstName],["Last name",contact.lastName],["Username",contact.username],["Phone",contact.phone],
    ["Contact",contact.isContact],["Bot",contact.isBot],["Deleted account",contact.isDeleted],["Verified",contact.isVerified],["Premium",contact.isPremium],
  ] as const;
  return <><h3 dir="auto">{contact.displayName||t("Name unavailable")}</h3><dl className="profile-fields">{fields.filter(([,value])=>value!==null).map(([label,value])=><div key={label}>
    <dt>{t(label)}</dt><dd dir="auto">{typeof value==="boolean"?t(value?"Yes":"No"):value}</dd></div>)}</dl></>;
}
export function ContactLookupPanel({client,account,plugin,available,close}: {
  client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null),photo=useRef<ProfilePhotoHandle>(null);
  const [mode,setMode]=useState<"username"|"phone">(plugin.capabilities?.["lookup.username"]===true?"username":"phone"),[query,setQuery]=useState("");
  const session=useMemo(()=>contactLookup(client,account.accountId),[client,account.accountId]),ledger=useMemo(()=>userWork(client),[client]);
  const allowed=useRef({account,plugin,available}),watch=useRef<{session:typeof session;controller:ReturnType<typeof watchLookup>}|null>(null),[,render]=useState(0);
  const state=session.snapshot(),controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot();
  useLayoutEffect(()=>{allowed.current={account,plugin,available};if(!available||!lookupAvailable(account,plugin,mode)){session.invalidate();setQuery("");render(value=>value+1);}},[account,plugin,available,mode,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const next=watchLookup(client,account.accountId,session,()=>render(value=>value+1),kind=>{
    const current=allowed.current;return current.available&&lookupAvailable(current.account,current.plugin,kind);
  },()=>setQuery(""),()=>photo.current?.invalidate());watch.current={session,controller:next};return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session]);
  const canRead=available&&lookupAvailable(account,plugin,mode)&&watching?.watching&&!state.busy&&!ledger.writing(account.accountId);
  function edit(value:string){setQuery(value);session.edit();render(current=>current+1);}
  function submit(){if(!canRead||!controller)return;const value=query;setQuery("");void controller.read(mode,value);}
  return <dialog ref={dialog} className="account-dialog contact-lookup-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();if(!photo.current?.close())close();}}>
    <header><h2 id={heading}>{t("Find a user or chat")}</h2></header><div className="account-dialog-body">
      <p className="profile-context" dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen lookup.")}</p>}
      <form className="contact-lookup-form" onSubmit={event=>{event.preventDefault();submit();}}>
        <label>{t("Lookup by")}<select aria-label={t("Lookup by")} value={mode} onChange={event=>{setMode(event.target.value as "username"|"phone");edit("");}}>
          {plugin.capabilities?.["lookup.username"]===true&&<option value="username">{t("Username")}</option>}
          {plugin.capabilities?.["lookup.phone"]===true&&<option value="phone">{t("Phone")}</option>}</select></label>
        <label>{t(mode==="username"?"Username":"Phone")}<input type="text" autoComplete="off" spellCheck={false} aria-label={t("Lookup value")}
          inputMode={mode==="phone"?"tel":"text"} value={query} onChange={event=>edit(event.target.value)}/></label>
        <button type="submit" disabled={!canRead}>{t("Find")}</button>
      </form>
      {mode==="phone"&&<p>{t("Phone privacy may prevent a match. Attempts are limited to one per three seconds; nothing is imported.")}</p>}
      {state.busy&&<p role="status">{t("Looking up…")}</p>}
      {ledger.writing(account.accountId)&&<p role="status">{t("A user action is still pending for this account.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.value&&<section className="lookup-result" aria-label={t("Lookup result")}>
        {state.value.contact&&<><ContactFacts contact={state.value.contact}/>
          {!state.stale && <PersonCategoryEditor client={client}
            target={{ accountId: state.value.accountId, userId: state.value.contact.userId }}/>}
          <ProfilePhotoSection ref={photo} client={client} accountId={state.value.accountId} userId={state.value.contact.userId} accountLabel={account.label||t("Selected account")} userLabel={state.value.contact.displayName||t("Name unavailable")} context={state.value.photoContext}
            fresh={!state.stale&&!!watching?.watching&&available&&lookupAvailable(account,plugin,mode)&&plugin?.capabilities?.["profile.photos"]===true}
            current={controller?.current()??(()=>false)}/>{plugin.capabilities?.["contacts.edit"]===true&&<ContactActions client={client} accountId={account.accountId} user={state.value.contact}
          context={state.value.contactContext} fresh={!state.stale&&!!watching?.watching&&available&&lookupAvailable(account,plugin,mode)}
          proofCurrent={controller?.current()??(()=>false)} originCurrent={controller?.origin()??(()=>false)}/>}
          {state.value.contact.isBot===true&&discoveryProof(state.value.botContext)&&plugin.capabilities?.["bots.commands"]===true&&<BotCommandsBox client={client}
            source={{kind:"lookup",accountId:account.accountId,botContext:state.value.botContext}} available={available&&lookupAvailable(account,plugin,mode)} fresh={!state.stale&&!!watching?.watching}/>}</>}
        {state.value.conversation&&<><h3 dir="auto">{state.value.conversation.title||t("Unnamed chat")}</h3>
          <p>{t(state.value.conversation.kind==="group"?"Group":"Channel")}</p>
          {state.value.conversation.username!==null&&<p dir="auto">{t("Username")}: {state.value.conversation.username}</p>}
          {state.value.conversation.isForum!==null&&<p>{t("Forum")}: {t(state.value.conversation.isForum?"Yes":"No")}</p>}
          <p>{t("This is a lookup preview. It does not create or open a conversation.")}</p></>}
        {!state.value.contact&&!state.value.conversation&&<p>{t("Not found or unavailable.")}</p>}
      </section>}
    </div><footer><button type="button" onClick={close}>{t("Close lookup")}</button></footer>
  </dialog>;
}
