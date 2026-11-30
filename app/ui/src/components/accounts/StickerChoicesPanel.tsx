import { useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,StickerChoice,StickerSource } from "../../core";
import { useLocale } from "../../i18n";
import { stickerChoices,stickerProof,stickerWork,watchStickerChoices,type StickerIntent,type StickerResult } from "./stickerChoices";
import "./stickers.css";
export function stickersAvailable(account:AccountSummary,plugin:PluginSummary){
  return account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.phase==="running"
    &&(plugin.capabilities?.stickers===true||plugin.capabilities?.["stickers.favorites"]===true);
}
function ObservedSticker({item}:{item:StickerChoice}){
  const {t,formatNumber}=useLocale();return <>
    <h3 dir="auto">{item.emoji===null?t("Sticker without an emoji label"):item.emoji}</h3>
    <p>{t(item.format==="static"?"Static sticker":item.format==="animated"?"Animated sticker":"Video sticker")}
      {item.width!==null&&<> · {t("{width} px wide",{width:formatNumber(item.width)})}</>}
      {item.height!==null&&<> · {t("{height} px tall",{height:formatNumber(item.height)})}</>}
    </p>
  </>;
}
type Confirmation={intent:Readonly<StickerIntent>;preview:StickerChoice;source:StickerSource;current:()=>boolean};
export function StickerChoicesPanel({client,account,plugin,available,close}:{
  client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),sourceId=useId(),dialog=useRef<HTMLDialogElement>(null),[,render]=useState(0);
  const session=useMemo(()=>stickerChoices(client,account.accountId,plugin.capabilities?.stickers===true?"recent":"favorites"),[client,account.accountId]);
  const ledger=useMemo(()=>stickerWork(client),[client]),[confirmation,setConfirmation]=useState<Confirmation|null>(null),[result,setResult]=useState<StickerResult|null>(null);
  const state=session.snapshot(),sourceAvailable=plugin.capabilities?.[state.source==="recent"?"stickers":"stickers.favorites"]===true;
  const canManage=available&&plugin.capabilities?.["stickers.favorites"]===true&&typeof client.setStickerFavorite==="function";
  const allowed=useRef(available&&sourceAvailable),managing=useRef(canManage),watch=useRef<{session:typeof session;controller:ReturnType<typeof watchStickerChoices>}|null>(null);
  const controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot(),pending=ledger.writing(account.accountId);
  const disabled=!available||!sourceAvailable||!watching?.watching||state.busy||pending;
  useLayoutEffect(()=>{allowed.current=available&&sourceAvailable;if(!allowed.current){session.invalidate();render(value=>value+1);}},[available,sourceAvailable,session]);
  useLayoutEffect(()=>{const previous=managing.current;managing.current=canManage;if(previous&&!canManage){session.invalidate();setConfirmation(null);setResult(null);render(value=>value+1);}},[canManage,session]);
  useLayoutEffect(()=>{setConfirmation(null);setResult(null);},[session,state.origin]);
  useLayoutEffect(()=>{if(state.stale)setConfirmation(null);},[state.stale]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  useEffect(()=>{const next=watchStickerChoices(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current);watch.current={session,controller:next};
    return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session]);
  function confirm(item:StickerChoice){
    const context=state.value?.actionContext;if(disabled||!canManage||!stickerProof(context))return;const current=controller?.current(item);if(!current?.())return;
    setConfirmation({intent:Object.freeze({accountId:account.accountId,stickerId:item.stickerId,actionContext:context,favorite:state.source==="recent"}),preview:structuredClone(item),source:state.source,current});
  }
  async function submit(){
    if(!confirmation||disabled||!canManage||!confirmation.current())return;
    const original=controller!.origin(),current=()=>managing.current&&original(),intent=confirmation.intent;setConfirmation(null);setResult(null);
    const settled=await ledger.set(intent,current);if(current()&&settled)setResult(settled);
  }
  return <dialog ref={dialog} className="account-dialog sticker-choices-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Stickers")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      <p>{t("Sticker metadata only. Images are not loaded or sent.")}</p>
      <label className="account-field" htmlFor={sourceId}>{t("Sticker source")}<select id={sourceId} value={state.source} disabled={!available} onChange={event=>{
        session.choose(event.currentTarget.value as StickerSource);setConfirmation(null);setResult(null);render(value=>value+1);
      }}><option value="recent" disabled={plugin.capabilities?.stickers!==true}>{t("Recent stickers")}</option>
        <option value="favorites" disabled={plugin.capabilities?.["stickers.favorites"]!==true}>{t("Favorite stickers")}</option></select></label>
      <p>{t(state.source==="recent"?"Recent observations do not show whether a sticker is already a favorite.":"These stickers were observed in favorites.")}</p>
      {!sourceAvailable&&<p role="status">{t("This sticker source is unavailable. Choose an available source.")}</p>}
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen stickers.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.busy&&<p role="status">{t("Reading sticker observations…")}</p>}
      {pending&&<p role="status">{t("A favorite change is still pending for this account.")}</p>}
      {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Read stickers again before another change.")}</>}</p>}
      {state.value&&<>
        {!state.stale&&state.value.items.length===0&&<p>{t("No sticker observations were returned.")}</p>}
        {(!canManage||state.value.actionContext===null)&&<p>{t("These sticker observations are read-only.")}</p>}
        <ul className="sticker-choice-list" aria-label={t("Sticker observations")}>{state.value.items.slice(0,state.shown).map(item=><li key={item.stickerId}>
          <ObservedSticker item={item}/>{canManage&&stickerProof(state.value?.actionContext)&&<button type="button" disabled={disabled||state.stale} onClick={()=>confirm(item)}>{t(state.source==="recent"?"Add to favorites":"Remove from favorites")}</button>}
        </li>)}</ul><p>{t("Only a bounded prefix is shown. Other stickers may exist.")}</p>
      </>}
      {confirmation&&<section className="sticker-confirmation" role="group" aria-label={t("Confirm favorite change")}>
        <p>{t(confirmation.intent.favorite?"Add this sticker to favorites?":"Remove this sticker from favorites?")}</p>
        <ObservedSticker item={confirmation.preview}/><p>{t(confirmation.source==="recent"?"Previous favorite membership is unknown. This requests adding the sticker.":"This requests removing the observed sticker from favorites.")}</p>
        <div><button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button><button type="button" disabled={disabled||state.stale||!canManage} onClick={()=>void submit()}>{t("Confirm favorite change")}</button></div>
      </section>}
    </div><footer><button type="button" onClick={close}>{t("Close stickers")}</button>
      <button type="button" disabled={disabled} onClick={()=>{setConfirmation(null);setResult(null);void controller?.read();}}>{t(state.value?"Refresh stickers":"Read stickers")}</button>
      {state.value&&state.shown<state.value.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.more();render(value=>value+1);}}>{t("Show more observed stickers")}</button>}
    </footer>
  </dialog>;
}
