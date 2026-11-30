import { useEffect,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { BotCommandSource,CoreClient } from "../../core";
import { useLocale } from "../../i18n";
import { commandAccount,commandRead,watchDiscovery } from "./discoveryReads";
import "./discovery.css";
export function BotCommandsBox({client,source,available,fresh}: {client:CoreClient;source:BotCommandSource;available:boolean;fresh:boolean}){
  const {t,renderNotice}=useLocale(),[scope,setScope]=useState<"private"|"conversation">("private"),[visible,setVisible]=useState(false),[,render]=useState(0);
  const selected:BotCommandSource=source.kind==="sender"?{...source,scope}:source,key=JSON.stringify(selected);
  const session=useMemo(()=>commandRead(client,selected),[client,key]),allowed=useRef(false),section=useRef<HTMLElement>(null),button=useRef<HTMLButtonElement>(null);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchDiscovery>}|null>(null),state=session.snapshot();
  const controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot();
  useLayoutEffect(()=>{allowed.current=available&&fresh;if(!allowed.current){session.invalidate();render(value=>value+1);}},[available,fresh,session]);
  useEffect(()=>{const next=watchDiscovery(client,commandAccount(selected),()=>session.invalidate(),()=>render(value=>value+1),()=>allowed.current,undefined,selected.kind==="sender"?selected.thread.chatId:undefined);
    watch.current={session,controller:next};return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session]);
  function read(){setVisible(true);void controller?.read(()=>session.read());}
  function hide(){session.hide();setVisible(false);render(value=>value+1);if(button.current?.disabled)section.current?.focus({preventScroll:true});else button.current?.focus({preventScroll:true});}
  return <section className="bot-commands-box" aria-label={t("Command observations")} ref={section} tabIndex={-1}>
    {source.kind==="sender"&&<label>{t("Command context")}<select aria-label={t("Command context")} value={scope} onChange={event=>setScope(event.target.value as "private"|"conversation")}>
      <option value="private">{t("Private bot context")}</option><option value="conversation">{t("This conversation")}</option></select></label>}
    <div className="discovery-buttons"><button type="button" ref={button} disabled={!available||!fresh||!watching?.watching||state.busy} onClick={read}>
      {t(visible?"Refresh commands":source.kind==="sender"?"Check sender commands":"Read bot commands")}</button>
      {visible&&<button type="button" onClick={hide}>{t("Hide commands")}</button>}</div>
    {visible&&<>
      {state.busy&&<p role="status">{t("Reading commands…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch the command source. Close and reopen its card.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.value&&<><p>{t(state.value.scope==="private"?"Commands observed in private bot context.":"Commands observed for this conversation, not a topic-specific scope.")}</p>
        {state.value.commands.length===0&&<p>{t("The bot returned an empty command list.")}</p>}
        <ul className="bot-command-list">{state.value.commands.map(command=><li key={command.command}><code dir="auto">{command.command}</code><p dir="auto">{command.description}</p></li>)}</ul></>}
    </>}
    {watching?.failed&&!visible&&<p role="status">{t("Could not watch the command source. Close and reopen its card.")}</p>}
  </section>;
}
