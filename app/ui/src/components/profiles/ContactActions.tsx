import { useEffect,useId,useLayoutEffect,useMemo,useState } from "react";
import type { ContactChange,ContactFields,CoreClient } from "../../core";
import { useLocale } from "../../i18n";
import { contactChangeError,preserveFields,type ContactObservation } from "./contactLookup";
import { userProof,userWork,type BlockResult,type ContactIntent } from "./userControls";

const labels={firstName:"First name",lastName:"Last name",phone:"Phone"} as const;
export function ContactActions({client,accountId,user,context,fresh,proofCurrent,originCurrent}: {
  client:CoreClient;accountId:string;user:ContactObservation;context?:string|null;fresh:boolean;proofCurrent:()=>boolean;originCurrent:()=>boolean;
}){
  const {t,renderNotice}=useLocale(),ledger=useMemo(()=>userWork(client),[client]),prefix=useId();
  const [,render]=useState(0),[mode,setMode]=useState<"add"|"edit"|null>(null),[fields,setFields]=useState<ContactFields>(preserveFields);
  const [confirmation,setConfirmation]=useState<(ContactIntent&{name:string|null})|null>(null),[submitted,setSubmitted]=useState<ContactChange|null>(null),[result,setResult]=useState<BlockResult|null>(null);
  useEffect(()=>ledger.subscribe(id=>{if(id===accountId)render(value=>value+1);}),[ledger,accountId]);
  useLayoutEffect(()=>{setMode(null);setFields(preserveFields());setConfirmation(null);setSubmitted(null);setResult(null);},[context]);
  useLayoutEffect(()=>{if(!fresh)setConfirmation(null);},[fresh]);
  const busy=ledger.writing(accountId),valid=userProof(context)&&user.isContact!==null,canAct=valid&&fresh&&!busy&&proofCurrent();
  const change:ContactChange|null=mode?{kind:mode,fields}:null,error=change?contactChangeError(change,user):null;
  function start(kind:"add"|"edit"){setMode(kind);setFields(preserveFields());setResult(null);setSubmitted(null);}
  function confirm(value:ContactChange){if(!canAct||!userProof(context)||contactChangeError(value,user))return;
    setConfirmation({accountId,userId:user.userId,contactContext:context,change:structuredClone(value),name:user.displayName});}
  async function submit(){
    if(!confirmation||!canAct)return;const {name:_,...intent}=confirmation,current=originCurrent;setConfirmation(null);setSubmitted(intent.change);setResult(null);
    const value=await ledger.contact(intent,current);if(current()&&value)setResult(value);
  }
  if(!valid)return null;
  return <section className="contact-actions" aria-label={t("Contact actions")}>
    {busy&&<p role="status">{t("A user action is still pending for this account.")}</p>}
    {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Read the contact again before another action.")}</>}</p>}
    {result?.kind==="unknown"&&submitted&&<section className="contact-submitted" aria-label={t("Unconfirmed contact change")}>
      <p>{t(submitted.kind==="remove"?"The requested removal is unconfirmed.":"The requested contact fields are unconfirmed.")}</p>
      {submitted.kind!=="remove"&&<ul>{(["firstName","lastName","phone"] as const).filter(field=>submitted.fields[field].kind==="set").map(field=><li key={field}>{t(labels[field])}</li>)}</ul>}
      <button type="button" onClick={()=>{setSubmitted(null);setMode(null);setFields(preserveFields());}}>{t("Dismiss unconfirmed details")}</button>
    </section>}
    {!mode&&<div className="contact-buttons">{user.isContact===false?<button type="button" disabled={!canAct} onClick={()=>start("add")}>{t("Add contact")}</button>:<>
      <button type="button" disabled={!canAct} onClick={()=>start("edit")}>{t("Edit contact")}</button>
      <button type="button" disabled={!canAct} onClick={()=>confirm({kind:"remove"})}>{t("Remove contact")}</button></>}</div>}
    {mode&&<section role="group" aria-label={t(mode==="add"?"New contact fields":"Contact field changes")}>
      <p>{t("Preserve uses only observed native fields. Unavailable existing fields cannot be guessed or cleared.")}</p>
      {mode==="add"&&<p>{t("For a new contact, optional last name and phone may start empty. A first name is required.")}</p>}
      {(["firstName","lastName","phone"] as const).map(field=><div className="contact-field" key={field}>
        <label htmlFor={`${prefix}-${field}-intent`}>{t(labels[field])}</label>
        <select id={`${prefix}-${field}-intent`} aria-label={t("{field} intent",{field:t(labels[field])})} value={fields[field].kind} disabled={!canAct}
          onChange={event=>setFields(current=>({...current,[field]:event.target.value==="set"?{kind:"set",value:""}:{kind:"preserve"}}))}>
          <option value="preserve">{t("Preserve")}</option><option value="set">{t("Set explicitly")}</option></select>
        {fields[field].kind==="set"&&<input type="text" id={`${prefix}-${field}-value`} aria-label={t("New {field}",{field:t(labels[field])})}
          autoComplete="off" spellCheck={false} inputMode={field==="phone"?"tel":"text"} disabled={!canAct} value={fields[field].value}
          onChange={event=>{const value=event.target.value;setFields(current=>({...current,[field]:{kind:"set",value}}));}}/>}
      </div>)}
      {error&&<p role="status">{renderNotice(error)}</p>}
      <div className="contact-buttons"><button type="button" onClick={()=>{setMode(null);setFields(preserveFields());setConfirmation(null);}}>{t("Cancel field changes")}</button>
        <button type="button" disabled={!canAct||!!error} onClick={()=>change&&confirm(change)}>{t("Review contact change")}</button></div>
    </section>}
    {confirmation&&<section className="user-block-confirmation" role="group" aria-label={t("Confirm contact change")}>
      <p>{t(confirmation.change.kind==="remove"?"Remove this contact from the address book?":"Apply these explicit contact field choices?")} <strong dir="auto">{confirmation.name||t("Name unavailable")}</strong></p>
      {confirmation.change.kind==="remove"?<p>{t("Chats and messages will stay.")}</p>:<ul>{(["firstName","lastName","phone"] as const).map(field=><li key={field}>
        {t(labels[field])}: {t(confirmation.change.kind!=="remove"&&confirmation.change.fields[field].kind==="set"?"Set explicitly":"Preserve")}</li>)}</ul>}
      <div><button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button>
        <button type="button" disabled={!canAct} onClick={()=>void submit()}>{t("Confirm contact change")}</button></div>
    </section>}
  </section>;
}
