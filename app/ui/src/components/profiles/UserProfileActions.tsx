import { useEffect,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { CommonChatsView,CoreClient,PluginSummary,ProfileView } from "../../core";
import { useLocale } from "../../i18n";
import { failureText } from "../thread/shared";
import { userProof,userWork,type BlockIntent,type BlockResult } from "./userControls";

export function UserProfileActions({client,view,plugin,fresh,proofCurrent,originCurrent}: {
  client:CoreClient;view:ProfileView;plugin?:PluginSummary|null;fresh:boolean;proofCurrent:()=>boolean;originCurrent:()=>boolean;
}){
  const {t,renderNotice}=useLocale(),ledger=useMemo(()=>userWork(client),[client]);
  const [,render]=useState(0),[confirmation,setConfirmation]=useState<(BlockIntent&{name:string|null})|null>(null);
  const [result,setResult]=useState<BlockResult|null>(null),[common,setCommon]=useState<CommonChatsView|null>(null),[notice,setNotice]=useState("");
  const alive=useRef(false),generation=useRef(0),context=view.userContext;
  useEffect(()=>{alive.current=true;return()=>{alive.current=false;++generation.current;};},[]);
  useEffect(()=>ledger.subscribe(accountId=>{if(accountId===view.accountId)render(value=>value+1);}),[ledger,view.accountId]);
  useLayoutEffect(()=>{++generation.current;setCommon(null);setNotice("");setConfirmation(null);},[context,fresh]);
  useLayoutEffect(()=>{setResult(null);},[context]);
  const valid=userProof(context),busy=ledger.writing(view.accountId),reading=ledger.readingCommon(view.accountId,view.profile.userId);
  const canAct=valid&&fresh&&!busy&&proofCurrent();
  async function readCommon(){
    if(!canAct||reading||!userProof(context))return;const original=++generation.current;setNotice("");setCommon(null);
    const current=()=>alive.current&&original===generation.current&&proofCurrent();
    try{const value=await ledger.common(view.accountId,view.profile.userId,context,current);if(current()&&value)setCommon(value);}
    catch(cause){if(current())setNotice(failureText(cause));}
  }
  async function submit(){
    if(!confirmation||!canAct)return;const {name:_,...intent}=confirmation;setConfirmation(null);setResult(null);
    const current=()=>alive.current&&originCurrent();const value=await ledger.write(intent,current);if(current()&&value)setResult(value);
  }
  if(!valid)return null;
  return <section className="user-profile-actions" aria-label={t("User actions")}>
    {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Refresh before another blocking action.")}</>}</p>}
    {busy&&<p role="status">{t("A blocking action is still pending for this account.")}</p>}
    {plugin?.capabilities?.common_chats===true&&<div className="profile-common-chats">
      <button type="button" disabled={!canAct||reading} onClick={()=>void readCommon()}>{t(common?"Refresh common chats":"Common chats")}</button>
      {reading&&<p role="status">{t("Reading common chats…")}</p>}
      {notice&&<p role="status">{renderNotice(notice)}</p>}
      {common&&<section aria-label={t("Common chat preview")}><h4>{t("Common chats")}</h4>
        <p>{t("Up to {limit} common chats; the list may be incomplete.",{limit:32})}</p>
        {common.items.length===0&&<p>{t("No common chats were returned.")}</p>}
        <ul>{common.items.map(chat=><li key={chat.chatId}><strong dir="auto">{chat.title||t("Unnamed chat")}</strong>
          <span>{t(chat.kind==="group"?"Group":"Channel")}</span>
          {chat.username!==null&&<span dir="auto">{t("Username")}: {chat.username}</span>}
          {chat.isForum!==null&&<span>{t("Forum")}: {t(chat.isForum?"Yes":"No")}</span>}</li>)}</ul>
        <button type="button" onClick={()=>setCommon(null)}>{t("Hide common chats")}</button></section>}
    </div>}
    {plugin?.capabilities?.blocked===true&&view.profile.isBlocked!==null&&<button type="button" disabled={!canAct}
      onClick={()=>setConfirmation({accountId:view.accountId,userId:view.profile.userId,userContext:context,blocked:!view.profile.isBlocked,name:view.profile.displayName})}>
      {t(view.profile.isBlocked?"Unblock user":"Block user")}</button>}
    {confirmation&&<section className="user-block-confirmation" role="group" aria-label={t("Confirm blocking change")}>
      <p>{t(confirmation.blocked?"Block this user?":"Unblock this user?")} <strong dir="auto">{confirmation.name||t("Name unavailable")}</strong></p>
      <div><button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button>
        <button type="button" disabled={!canAct} onClick={()=>void submit()}>{t(confirmation.blocked?"Confirm block":"Confirm unblock")}</button></div>
    </section>}
  </section>;
}
