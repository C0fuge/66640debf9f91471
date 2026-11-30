import { useCallback,useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,StickerChoice,StickerSource,StickerSendTarget } from "../../core";
import { useLocale } from "../../i18n";
import { stickerCapability,stickerChoices,stickerProof,stickerWork,watchStickerChoices,type StickerIntent,type StickerResult } from "./stickerChoices";
import { stickerPreview } from "./stickerPreview";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { StickerPreviewSection } from "./StickerPreviewSection";
import { sendTargetKey } from "../composer/stickerSends";
import { ObservedSticker,type StickerSendPanel } from "./stickerPresentation";
import { StickerPacksPanel } from "./StickerPacksPanel";
import type { AssociatedPackSelection } from "./stickerPacks";
import "./stickers.css";
export function stickersAvailable(account:AccountSummary,plugin:PluginSummary){
  return account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.phase==="running"
    &&(stickerCapability(plugin,"stickers")||stickerCapability(plugin,"stickers.favorites"));
}
type Confirmation={intent:Readonly<StickerIntent>;preview:StickerChoice;source:StickerSource;current:()=>boolean};
export function StickerChoicesPanel({client,account,plugin,available,close,send}:{
  client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;
  send?:StickerSendPanel;
}){
  const {t,renderNotice}=useLocale(),heading=useId(),sourceId=useId(),previewHeading=useId(),dialog=useRef<HTMLDialogElement>(null),[,render]=useState(0);
  const [associated,setAssociated]=useState<AssociatedPackSelection|null>(null),associatedOpener=useRef<HTMLButtonElement|null>(null);
  const targetKey=send?sendTargetKey(send.target):null;
  const session=useMemo(()=>stickerChoices(client,account.accountId,stickerCapability(plugin,"stickers")?"recent":"favorites",send?structuredClone(send.target):undefined),[client,account.accountId,targetKey]);
  const ledger=useMemo(()=>stickerWork(client),[client]),[confirmation,setConfirmation]=useState<Confirmation|null>(null),[result,setResult]=useState<StickerResult|null>(null);
  const preview=useMemo(()=>stickerPreview(client),[client,account.accountId]),image=preview.snapshot(),previewOpener=useRef<HTMLButtonElement|null>(null);
  const player=useMemo(()=>cachedMediaPlayer(()=>preview.snapshot().source),[preview]),{clear:clearImage}=player;
  const clearPreview=useCallback(()=>{clearImage();preview.invalidate();},[clearImage,preview]);
  const invalidatePane=useCallback(()=>{clearPreview();send?.invalidate();},[clearPreview,send?.invalidate]);
  const state=session.snapshot(),sourceAvailable=stickerCapability(plugin,state.source==="recent"?"stickers":"stickers.favorites");
  const canManage=available&&stickerCapability(plugin,"stickers.favorites")&&typeof client.setStickerFavorite==="function";
  const previewAvailable=available&&stickerCapability(plugin,"stickers")&&typeof client.openStickerThumbnail==="function"&&typeof client.cachedMediaSource==="function";
  const clipAvailable=available&&stickerCapability(plugin,"stickers")&&typeof client.openStickerClip==="function"&&typeof client.cachedMediaSource==="function";
  const clipAllowed=useRef(clipAvailable);
  const previewAllowed=useRef(previewAvailable);
  const allowed=useRef(available&&sourceAvailable),managing=useRef(canManage),watch=useRef<{session:typeof session;controller:ReturnType<typeof watchStickerChoices>}|null>(null);
  const controller=watch.current?.session===session?watch.current.controller:null,watching=controller?.snapshot(),pending=ledger.writing(account.accountId);
  const disabled=!available||!sourceAvailable||!watching?.watching||state.busy||pending;
  useLayoutEffect(()=>{allowed.current=available&&sourceAvailable;if(!allowed.current){session.invalidate();render(value=>value+1);}},[available,sourceAvailable,session]);
  useLayoutEffect(()=>{const previous=previewAllowed.current;previewAllowed.current=previewAvailable;if(previous&&!previewAvailable){
    clearPreview();session.invalidate();setConfirmation(null);setResult(null);render(value=>value+1);
  }},[previewAvailable,clearPreview,session]);
  useLayoutEffect(()=>{const previous=clipAllowed.current;clipAllowed.current=clipAvailable;if(previous&&!clipAvailable){clearPreview();session.invalidate();render(value=>value+1);}},[clipAvailable,clearPreview,session]);
  useLayoutEffect(()=>{if(state.stale)clearPreview();},[state.origin,state.stale,session,clearPreview]);
  useLayoutEffect(()=>{const previous=managing.current;managing.current=canManage;if(previous&&!canManage){session.invalidate();setConfirmation(null);setResult(null);render(value=>value+1);}},[canManage,session]);
  useLayoutEffect(()=>{setConfirmation(null);setResult(null);setAssociated(null);send?.invalidate();},[session,state.origin]);
  useLayoutEffect(()=>{if(state.stale)setConfirmation(null);},[state.stale]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>{clearPreview();element.close();};},[clearPreview]);
  useEffect(()=>preview.subscribe(()=>render(value=>value+1)),[preview]);
  useEffect(()=>{const next=watchStickerChoices(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current,invalidatePane);watch.current={session,controller:next};
    return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[session,invalidatePane]);
  function loadPreview(item:StickerChoice,opener:HTMLButtonElement){
    const context=state.value?.previewContext,current=controller?.previewCurrent(item);
    if(disabled||!previewAvailable||image.busy||!stickerProof(context)||!current?.())return;
    clearImage();previewOpener.current=opener;
    void preview.open({purpose:"stickerThumbnail",accountId:account.accountId,stickerId:item.stickerId,previewContext:context},item,()=>previewAllowed.current&&current());
  }
  function loadClip(item:StickerChoice,opener:HTMLButtonElement){
    const context=state.value?.clipContext,current=controller?.clipCurrent(item);
    if(disabled||!clipAvailable||image.busy||item.format!=="video"||!stickerProof(context)||!current?.())return;
    clearImage();previewOpener.current=opener;
    void preview.open({purpose:"stickerClip",accountId:account.accountId,stickerId:item.stickerId,clipContext:context},item,()=>clipAllowed.current&&current());
  }
  function closePreview(){clearPreview();if(previewOpener.current?.isConnected&&!previewOpener.current.disabled)previewOpener.current.focus();previewOpener.current=null;}
  function inspectPack(item:StickerChoice,opener:HTMLButtonElement){const proof=state.value?.choicePackContext,current=controller?.packCurrent(item),origin=controller?.origin();
    if(disabled||!stickerCapability(plugin,"stickers")||!stickerProof(proof)||!current?.()||!origin)return;
    invalidatePane();setConfirmation(null);associatedOpener.current=opener;setAssociated({stickerId:item.stickerId,choicePackContext:proof,current,origin});
  }
  function closeAssociated(){setAssociated(null);if(associatedOpener.current?.isConnected&&!associatedOpener.current.disabled)associatedOpener.current.focus();associatedOpener.current=null;}
  function confirm(item:StickerChoice){
    const context=state.value?.actionContext;if(disabled||!canManage||!stickerProof(context))return;const current=controller?.current(item);if(!current?.())return;
    send?.invalidate();setConfirmation({intent:Object.freeze({accountId:account.accountId,stickerId:item.stickerId,actionContext:context,favorite:state.source==="recent"}),preview:structuredClone(item),source:state.source,current});
  }
  function chooseSend(item:StickerChoice){const context=state.value?.sendContext,current=controller?.sendCurrent(item);
    if(!send||disabled||send.busy||!send.available||!stickerProof(context)||!current?.())return;
    setConfirmation(null);send.choose(item,context,current,()=>{clearPreview();session.previous();render(value=>value+1);});
  }
  async function submit(){
    if(!confirmation||disabled||!canManage||!confirmation.current())return;
    const original=controller!.origin(),current=()=>managing.current&&original(),intent=confirmation.intent;setConfirmation(null);setResult(null);
    const settled=await ledger.set(intent,current);if(current()&&settled)setResult(settled);
  }
  return <><dialog ref={dialog} className="account-dialog sticker-choices-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Stickers")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      <p>{t(send?"Images and videos load only when requested. Sending requires a separate explicit confirmation.":"Images and videos load only when requested. Stickers are not sent.")}</p>
      <label className="account-field" htmlFor={sourceId}>{t("Sticker source")}<select id={sourceId} value={state.source} disabled={!available} onChange={event=>{
        invalidatePane();session.choose(event.currentTarget.value as StickerSource);setConfirmation(null);setResult(null);render(value=>value+1);
      }}><option value="recent" disabled={!stickerCapability(plugin,"stickers")}>{t("Recent stickers")}</option>
        <option value="favorites" disabled={!stickerCapability(plugin,"stickers.favorites")}>{t("Favorite stickers")}</option></select></label>
      <p>{t(state.source==="recent"?"Recent observations do not show whether a sticker is already a favorite.":"These stickers were observed in favorites.")}</p>
      {!sourceAvailable&&<p role="status">{t("This sticker source is unavailable. Choose an available source.")}</p>}
      {!watching?.watching&&!watching?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen stickers.")}</p>}
      {state.notice&&!watching?.failed&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.busy&&<p role="status">{t("Reading sticker observations…")}</p>}
      {pending&&<p role="status">{t(ledger.operation(account.accountId)==="favorite"?"A favorite change is still pending for this account.":"A sticker write is still pending for this account.")}</p>}
      {image.busy&&!image.item&&<p role="status">{t("A media preview is still opening. Wait for it to finish.")}</p>}
      {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Read stickers again before another change.")}</>}</p>}
      {state.value&&<>
        {!state.stale&&state.value.items.length===0&&<p>{t("No sticker observations were returned.")}</p>}
        {send&&state.value.sendContext===null&&<p>{t("Sending is unavailable for these sticker observations and destination.")}</p>}
        {(!canManage||state.value.actionContext===null)&&<p>{t("These sticker observations are read-only.")}</p>}
        <ul className="sticker-choice-list" aria-label={t("Sticker observations")}>{state.value.items.slice(0,state.shown).map(item=><li key={item.stickerId}>
          <ObservedSticker item={item}/>{stickerCapability(plugin,"stickers")&&typeof client.getStickerChoicePack==="function"&&stickerProof(state.value?.choicePackContext)&&<button type="button" disabled={disabled||state.stale} onClick={event=>inspectPack(item,event.currentTarget)}>{t("Associated pack")}</button>}{previewAvailable&&stickerProof(state.value?.previewContext)&&<button type="button" disabled={disabled||state.stale||image.busy} onClick={event=>loadPreview(item,event.currentTarget)}>{t("Load static preview")}</button>}
          {item.format==="video"&&(clipAvailable&&stickerProof(state.value?.clipContext)?<button type="button" disabled={disabled||state.stale||image.busy} onClick={event=>loadClip(item,event.currentTarget)}>{t("Load video")}</button>:<p>{t("Video playback is unavailable for this sticker or platform.")}</p>)}
          {send&&stickerProof(state.value?.sendContext)&&<button type="button" disabled={disabled||state.stale||send.busy||!send.available} onClick={()=>chooseSend(item)}>{t("Send this sticker")}</button>}
          {canManage&&stickerProof(state.value?.actionContext)&&<button type="button" disabled={disabled||state.stale} onClick={()=>confirm(item)}>{t(state.source==="recent"?"Add to favorites":"Remove from favorites")}</button>}
        </li>)}</ul><p>{t("Only a bounded prefix is shown. Other stickers may exist.")}</p>
      </>}
      <StickerPreviewSection key={image.source??"unloaded"} preview={preview} state={image} heading={previewHeading} player={player} close={closePreview}/>
      {!associated&&send?.content}
      {confirmation&&<section className="sticker-confirmation" role="group" aria-label={t("Confirm favorite change")}>
        <p>{t(confirmation.intent.favorite?"Add this sticker to favorites?":"Remove this sticker from favorites?")}</p>
        <ObservedSticker item={confirmation.preview}/><p>{t(confirmation.source==="recent"?"Previous favorite membership is unknown. This requests adding the sticker.":"This requests removing the observed sticker from favorites.")}</p>
        <div><button type="button" onClick={()=>setConfirmation(null)}>{t("Cancel")}</button><button type="button" disabled={disabled||state.stale||!canManage} onClick={()=>void submit()}>{t("Confirm favorite change")}</button></div>
      </section>}
    </div><footer><button type="button" onClick={close}>{t("Close stickers")}</button>
      <button type="button" disabled={disabled} onClick={()=>{invalidatePane();setConfirmation(null);setResult(null);void controller?.read();}}>{t(state.value?"Refresh stickers":"Read stickers")}</button>
      {state.value&&state.shown<state.value.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.more();render(value=>value+1);}}>{t("Show more observed stickers")}</button>}
    </footer>
  </dialog>{associated&&<StickerPacksPanel client={client} account={account} plugin={plugin} available={available} close={closeAssociated} send={send} choice={associated}/>}</>;
}
