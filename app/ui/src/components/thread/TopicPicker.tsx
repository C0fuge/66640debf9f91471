import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,ThreadKey,TopicSource,TopicSummary } from "../../core";
import { topicPages,watchTopics } from "./topics";
import { threadId } from "./shared";
export function TopicPicker({client,thread,account,plugin,title,remoteAvailable,select,whole,close}:{
  client:CoreClient;thread:ThreadKey;account?:AccountSummary|null;plugin?:PluginSummary|null;title:string|null;remoteAvailable:boolean;
  select:(topic:TopicSummary)=>void;whole:()=>void;close:()=>void;
}){
  const session=useMemo(()=>topicPages(client,thread),[client,threadId(thread)]);
  const watch=useRef<{session:typeof session;controller:ReturnType<typeof watchTopics>}|null>(null),remote=useRef(remoteAvailable);
  const dialog=useRef<HTMLDialogElement>(null);const [,render]=useState(0),heading=useId(),sourceId=useId();
  const current=watch.current?.session===session?watch.current.controller:null,watching=current?.snapshot(),state=session.snapshot();
  useLayoutEffect(()=>{remote.current=remoteAvailable;},[remoteAvailable]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const controller=watchTopics(client,thread,session,()=>render(value=>value+1),source=>source==="cache"||remote.current);
    watch.current={session,controller};return()=>{controller.dispose();if(watch.current?.controller===controller)watch.current=null;};
  },[session]);
  function read(source:TopicSource){session.configure(source);void current?.read(true);render(value=>value+1);}
  const disabled=!watching?.watching||state.busy;
  return <dialog ref={dialog} className="message-action-dialog topic-picker" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <h2 id={heading}>Topics</h2><p className="thread-secondary" dir="auto">{account?.label||"Selected account"} · {plugin?.name||"Messenger"} · {title||"Forum"}</p>
    <p>Cached topic metadata. This is not a complete forum inventory.</p>
    <button type="button" onClick={whole}>Whole chat</button>
    <label htmlFor={sourceId}>Topic source</label><select id={sourceId} value={state.source} onChange={event=>{
      session.configure(event.target.value as TopicSource);render(value=>value+1);
    }}><option value="cache">Cached topics</option><option value="remote" disabled={!remoteAvailable}>Remote topics</option></select>
    {!remoteAvailable&&<p>Remote topics are unavailable. Cached topics remain available.</p>}
    {!watching?.watching&&!watching?.failed&&<p role="status">Watching account changes…</p>}
    {watching?.failed&&<p role="status">Could not watch account changes. Close and reopen topics.</p>}
    {state.busy&&<p role="status">Loading topics…</p>}
    {state.notice&&!watching?.failed&&<p role="status">{state.notice}</p>}
    {!state.busy&&state.loaded&&!state.stale&&!state.items.length&&<p>No topics were returned from this source.</p>}
    <ul className="topic-preview-list" aria-label="Cached topic choices">{state.items.map(topic=><li key={topic.thread.topicId}>
      <button type="button" className="topic-choice" disabled={disabled||state.stale} onClick={()=>select(topic)} aria-label={`Open topic ${topic.title||"Unnamed topic"}`}>
        <strong dir="auto">{topic.iconEmoji&&<span aria-hidden="true">{topic.iconEmoji} </span>}{topic.title||"Unnamed topic"}</strong>
        <span>{[topic.isGeneral?"General":null,topic.pinned?"Pinned":null,topic.closed?"Closed":null,topic.hidden?"Hidden":null].filter(Boolean).join(" · ")}</span>
        <span>Cached unread: {topic.unreadCount}</span>
        {topic.lastMessagePreview!==null&&<span dir="auto">{topic.lastMessagePreview}</span>}
      </button></li>)}</ul>
    {state.loaded&&!state.stale&&!state.more&&<p>End of this topic page chain.</p>}
    {state.capped&&<p>More topics may exist. Reload to start another review.</p>}
    <div className="message-action-buttons"><button type="button" onClick={close}>Close topics</button>
      <button type="button" disabled={disabled} onClick={()=>read("cache")}>Reload cached topics</button>
      <button type="button" disabled={disabled||!remoteAvailable} onClick={()=>read("remote")}>Refresh topics</button>
      {state.more&&<button type="button" disabled={disabled||!state.canLoad||state.source==="remote"&&!remoteAvailable} onClick={()=>void current?.read(false)}>Load more topics</button>}</div>
  </dialog>;
}
