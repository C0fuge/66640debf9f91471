import { useLocale } from "../../i18n";
import { MessagePreview } from "../../preferences/MessagePreview";
import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState,useSyncExternalStore } from "react";
import type { AccountSummary,CoreClient,PluginSummary,ThreadKey,TopicSource,TopicSummary } from "../../core";
import { topicPages,watchTopics } from "./topics";
import { threadId } from "./shared";
import { TopicManagementPanel } from "./TopicManagementPanel";
import { topicManagementFor } from "./topicManagement";
export function TopicPicker({client,thread,account,plugin,title,remoteAvailable,select,whole,close}:{
  client:CoreClient;thread:ThreadKey;account?:AccountSummary|null;plugin?:PluginSummary|null;title:string|null;remoteAvailable:boolean;
  select:(topic:TopicSummary,fromPicker?:true)=>void;whole:()=>void;close:()=>void;
}){
  const { t, renderNotice, formatNumber } = useLocale();
  const session=useMemo(()=>topicPages(client,thread),[client,threadId(thread)]);
  const management=useMemo(()=>topicManagementFor(client,thread),[client,threadId(thread)]);
  const managementState=useSyncExternalStore(management.subscribe,management.snapshot);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchTopics>}|null>(null),remote=useRef(remoteAvailable);
  const dialog=useRef<HTMLDialogElement>(null);const [,render]=useState(0),heading=useId(),sourceId=useId();
  const current=watch.current?.session===session?watch.current.controller:null,watching=current?.snapshot(),state=session.snapshot();
  useLayoutEffect(()=>{remote.current=remoteAvailable;},[remoteAvailable]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const controller=watchTopics(client,thread,session,()=>render(value=>value+1),source=>source==="cache"||remote.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session]);
  function read(source:TopicSource){if(management.snapshot().busy)return;management.invalidate();session.configure(source);void current?.read(true);render(value=>value+1);}
  const disabled=!watching?.watching||state.busy||managementState.busy;
  return <dialog ref={dialog} className="message-action-dialog topic-picker" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <h2 id={heading}>{t("Topics")}</h2><p className="thread-secondary" dir="auto">{account?.label||t("Selected account")} · {plugin?.name||t("Messenger")} · {title||t("Forum")}</p>
    <p>{t("Cached topic metadata. This is not a complete forum inventory.")}</p>
    <button type="button" onClick={whole}>{t("Whole chat")}</button>
    <label htmlFor={sourceId}>{t("Topic source")}</label><select id={sourceId} value={state.source} onChange={event=>{
      management.invalidate();session.configure(event.target.value as TopicSource);render(value=>value+1);
    }}><option value="cache">{t("Cached topics")}</option><option value="remote" disabled={!remoteAvailable}>{t("Remote topics")}</option></select>
    {!remoteAvailable&&<p>{t("Remote topics are unavailable. Cached topics remain available.")}</p>}
    {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
    {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen topics.")}</p>}
    {state.busy&&<p role="status">{t("Loading topics…")}</p>}
    {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
    {!state.busy&&state.loaded&&!state.stale&&!state.items.length&&<p>{t("No topics were returned from this source.")}</p>}
    <ul className="topic-preview-list" aria-label={t("Cached topic choices")}>{state.items.map(topic=><li key={topic.thread.topicId}>
      <button type="button" className="topic-choice" disabled={disabled||state.stale} onClick={()=>select(topic,true)} aria-label={t("Open topic {title}", { title: topic.title || t("Unnamed topic") })}>
        <strong dir="auto">{topic.iconEmoji&&<span aria-hidden="true">{topic.iconEmoji} </span>}{topic.title||t("Unnamed topic")}</strong>
        <span>{[topic.isGeneral?t("General"):null,topic.pinned?t("Pinned"):null,topic.closed?t("Closed"):null,topic.hidden?t("Hidden"):null].filter(Boolean).join(" · ")}</span>
        <span>{t("Cached unread: {count}", { count: formatNumber(BigInt(topic.unreadCount)) })}</span>
        {topic.lastMessagePreview!==null&&<span dir="auto"><MessagePreview>{topic.lastMessagePreview}</MessagePreview></span>}
      </button></li>)}</ul>
    {state.loaded&&!state.stale&&!state.more&&<p>{t("End of this topic page chain.")}</p>}
    {state.capped&&<p>{t("More topics may exist. Reload to start another review.")}</p>}
    <TopicManagementPanel client={client} thread={thread} account={account} plugin={plugin} remoteAvailable={remoteAvailable}
      watching={watching?.watching===true} pages={session} changed={()=>render(value=>value+1)} select={select}/>
    <div className="message-action-buttons"><button type="button" onClick={close}>{t("Close topics")}</button>
      <button type="button" disabled={disabled} onClick={()=>read("cache")}>{t("Reload cached topics")}</button>
      <button type="button" disabled={disabled||!remoteAvailable} onClick={()=>read("remote")}>{t("Refresh topics")}</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad||state.source==="remote"&&!remoteAvailable} onClick={()=>void current?.read(false)}>{t("Load more topics")}</button>}</div>
  </dialog>;
}
