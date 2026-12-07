import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { CoreClient } from "../../core";
import { useLocale } from "../../i18n";
import { watchDiscovery } from "./discoveryReads";
import { messageDate } from "./history";
import { messageExtrasRead,translationLanguage,type MessageExtraTarget } from "./messageExtras";
import { RichText } from "./RichText";
import "./message-extras.css";

export function MessageExtrasPanel({client,target,available,title,context,close}:{
  client:CoreClient;target:MessageExtraTarget;available:boolean;title:string|null;context:string;close:()=>void;
}){
  const {t,renderNotice,locale}=useLocale(),heading=useId(),languageId=useId(),languageHelp=useId(),dialog=useRef<HTMLDialogElement>(null),allowed=useRef(available),[,render]=useState(0);
  const [language,setLanguage]=useState(""),key=JSON.stringify(target),session=useMemo(()=>messageExtrasRead(client,target),[client,key]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchDiscovery>}|null>(null),state=session.snapshot();
  const controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot();
  const readers=target.kind==="readers",translation=target.kind==="translation",callback=target.kind==="botButton";
  useLayoutEffect(()=>{allowed.current=available;if(!available){session.invalidate();render(value=>value+1);}},[available,session]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{
    const next=watchDiscovery(client,target.thread.accountId,()=>session.invalidate(),()=>render(value=>value+1),()=>allowed.current,undefined,target.thread.chatId);
    watch.current={session,controller:next};return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};
  },[session]);
  const disabled=!available||!watching?.watching||state.busy;
  const read=()=>void controller?.read(()=>session.read(language));
  return <dialog ref={dialog} className="account-dialog message-extras-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t(readers?"Message readers":translation?"Translation from the messenger":callback?"Bot button":"Voice transcription")}</h2></header>
    <div className="account-dialog-body">
      <p dir="auto">{context} · {title||t("Conversation")}</p>
      {callback&&target.button&&<p dir="auto"><strong>{target.button.label}</strong></p>}
      {(readers||translation)&&<p>{t(readers?"Observed readers only. This does not mark messages read.":"This read does not change the message or your draft.")}</p>}
      {translation&&<form onSubmit={event=>{event.preventDefault();if(!disabled&&translationLanguage(language))read();}}>
        <div className="account-field"><label htmlFor={languageId}>{t("Target language code")}</label>
          <input id={languageId} aria-describedby={languageHelp} autoFocus value={language} autoComplete="off" autoCapitalize="none" spellCheck={false} pattern="[a-z]{2}" aria-invalid={!!language&&!translationLanguage(language)}
            onChange={event=>{setLanguage(event.currentTarget.value);session.invalidate("");render(value=>value+1);}}/>
          <small id={languageHelp}>{t("Enter an exact lowercase two-letter language code.")}</small>
        </div>
      </form>}
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch the message source. Close and reopen this read.")}</p>}
      {state.busy&&<p role="status">{t(readers?"Reading message readers…":translation?"Reading translation…":callback?"Waiting for the bot…":"Requesting transcription…")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.readers&&<>
        {state.readers.users.length===0&&<p>{t("No readers were returned.")}</p>}
        <ul className="message-reader-list" aria-label={t("Reader observations")}>{state.readers.users.slice(0,state.shown).map(row=>{
          const date=row.at===null?null:messageDate(row.at,locale);
          return <li key={row.userId}><strong dir="auto">{row.name===null?t("Name unavailable"):row.name}</strong>
            {date?<time dateTime={date.iso}>{date.day} · {date.time}</time>:<span>{t("Read time unavailable")}</span>}</li>;
        })}</ul>
        <p>{t("These observations do not establish a complete list of readers.")}</p>
      </>}
      {state.translation&&<section className="message-translation-result" aria-label={t("Translated text")} dir="auto">
        {state.translation.text===""?<p>{t("The messenger returned an empty translation.")}</p>
          :<RichText key={JSON.stringify([state.generation,target,language,state.translation.text,state.translation.entities])} text={state.translation.text} entities={state.translation.entities}/>}
        {state.translation.fromLanguage!==null&&<p>{t("Observed source language")}: <span dir="auto">{state.translation.fromLanguage}</span></p>}
      </section>}
      {state.transcription&&<section className="message-translation-result" aria-label={t("Voice transcription")} dir="auto">
        {state.transcription.text&&<RichText text={state.transcription.text} entities={[]}/>}
        {state.transcription.pending&&<p role="status">{t("Telegram is still transcribing this message.")}</p>}
        {!state.transcription.pending&&!state.transcription.text&&<p>{t("Telegram returned an empty transcript.")}</p>}
      </section>}
      {state.botAnswer&&<section className="message-translation-result" aria-label={t("Bot response")} dir="auto">
        {state.botAnswer.text&&<RichText text={state.botAnswer.text} entities={[]}/>}
        {state.botAnswer.url&&<a href={state.botAnswer.url} target="_blank" rel="noopener noreferrer">{t("Open bot link")}</a>}
        {!state.botAnswer.text&&!state.botAnswer.url&&<p>{t("Button pressed.")}</p>}
      </section>}
    </div>
    <footer><button type="button" onClick={close}>{t("Close message read")}</button>
      <button type="button" autoFocus={!translation} disabled={disabled||translation&&!translationLanguage(language)||callback&&state.attempted} onClick={read}>{t(readers?(state.readers?"Refresh readers":"Read readers"):translation?(state.translation?"Refresh translation":"Read translation"):callback?"Press button":(state.transcription?"Check transcription":"Transcribe voice message"))}</button>
      {state.readers&&state.shown<state.readers.users.length&&<button type="button" disabled={disabled} onClick={()=>{session.more();render(value=>value+1);}}>{t("Show more observed readers")}</button>}
    </footer>
  </dialog>;
}
