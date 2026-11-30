import { useCallback,useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,StickerChoice,StickerPackSummary } from "../../core";
import { useLocale } from "../../i18n";
import { ObservedSticker,type StickerSendPanel } from "./StickerChoicesPanel";
import { stickerCapability,stickerProof,stickerWork } from "./stickerChoices";
import { stickerPacks } from "./stickerPacks";
import { watchStickerCatalog } from "./stickerCatalogReads";
import { stickerPreview } from "./stickerPreview";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { attachmentBytes } from "../thread/AttachmentSummary";
import { sendTargetKey } from "../composer/stickerSends";
import "./stickers.css";
function PackObservations({pack}:{pack:StickerPackSummary}){
  const {t,formatNumber}=useLocale();return <><h3 dir="auto">{pack.title||t("Sticker pack name unavailable")}</h3>
    {pack.shortName!==null&&<p dir="auto">{pack.shortName}</p>}
    {pack.count!==null&&<p>{t("Observed sticker count: {count}",{count:formatNumber(BigInt(pack.count))})}</p>}
    {pack.installed!==null&&<p>{t(pack.installed?"Observed as installed":"Observed as not installed")}</p>}</>;
}
export function StickerPacksPanel({client,account,plugin,available,close,send}:{client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;send?:StickerSendPanel}){
  const {t,renderNotice,locale}=useLocale(),heading=useId(),previewHeading=useId(),dialog=useRef<HTMLDialogElement>(null),backButton=useRef<HTMLButtonElement>(null),[,render]=useState(0);
  const targetKey=send?sendTargetKey(send.target):null,session=useMemo(()=>stickerPacks(client,account.accountId,send?structuredClone(send.target):undefined),[client,account.accountId,targetKey]);
  const preview=useMemo(()=>stickerPreview(client),[client,account.accountId]),image=preview.snapshot(),previewOpener=useRef<HTMLButtonElement|null>(null);
  const {clear:clearImage,retain:retainImage}=useMemo(()=>cachedMediaPlayer(()=>preview.snapshot().source),[preview]);
  const clearPreview=useCallback(()=>{clearImage();preview.invalidate();},[clearImage,preview]);
  const invalidated=useCallback(()=>{clearPreview();send?.invalidate();},[clearPreview,send?.invalidate]);
  const canRead=available&&stickerCapability(plugin,"stickers"),canPreview=canRead&&typeof client.openStickerThumbnail==="function"&&typeof client.cachedMediaSource==="function";
  const allowed=useRef(canRead),previewAllowed=useRef(canPreview),watcher=useRef<{session:typeof session;controller:ReturnType<typeof watchStickerCatalog>}|null>(null);
  const controller=watcher.current?.session===session?watcher.current.controller:null,watch=controller?.snapshot(),state=session.snapshot(),disabled=!canRead||!watch?.watching||state.busy||stickerWork(client).writing(account.accountId);
  useLayoutEffect(()=>{const was=allowed.current,hadPreview=previewAllowed.current;allowed.current=canRead;previewAllowed.current=canPreview;if(hadPreview&&!canPreview&&canRead){invalidated();session.previous();render(value=>value+1);}if(was&&!canRead){invalidated();session.invalidate();render(value=>value+1);}},[canRead,canPreview,session,invalidated]);
  useLayoutEffect(()=>{if(state.stale)clearPreview();},[state.detailEpoch,state.stale,clearPreview]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>{clearPreview();element.close();};},[clearPreview]);
  useLayoutEffect(()=>{if(state.selected){backButton.current?.scrollIntoView({block:"nearest",behavior:"instant"});backButton.current?.focus({preventScroll:true});}},[state.selected]);
  useEffect(()=>preview.subscribe(()=>render(value=>value+1)),[preview]);
  useEffect(()=>{const next=watchStickerCatalog(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current,invalidated,true);watcher.current={session,controller:next};
    return()=>{next.dispose();if(watcher.current?.controller===next)watcher.current=null;};},[client,account.accountId,session,invalidated]);
  function current(row:StickerChoice,purpose:"preview"|"send"){const original=purpose==="preview"?session.previewCurrent(row):session.sendCurrent(row);return()=>!!controller?.current()&&original();}
  function loadPreview(row:StickerChoice,opener:HTMLButtonElement){const proof=state.detail?.previewContext,active=current(row,"preview");
    if(disabled||!canPreview||image.busy||!stickerProof(proof)||!active())return;clearImage();previewOpener.current=opener;
    void preview.open({purpose:"stickerThumbnail",accountId:account.accountId,stickerId:row.stickerId,previewContext:proof},row,()=>previewAllowed.current&&active());
  }
  function choose(row:StickerChoice){const proof=state.detail?.sendContext,active=current(row,"send");
    if(!send||disabled||send.busy||!send.available||!stickerProof(proof)||!active())return;
    send.choose(row,proof,active,()=>{clearPreview();session.previous();render(value=>value+1);});
  }
  function closePreview(){clearPreview();if(previewOpener.current?.isConnected&&!previewOpener.current.disabled)previewOpener.current.focus();previewOpener.current=null;}
  function open(pack:StickerPackSummary){invalidated();void controller?.run(()=>session.open(pack));}
  return <dialog ref={dialog} className="account-dialog sticker-choices-panel sticker-packs-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Sticker packs")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      <p>{t(send?"Images load only when requested. Sending requires a separate explicit confirmation.":"Images load only when you request a static preview. Stickers are not sent.")}</p>
      {!watch?.watching&&!watch?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watch?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen stickers.")}</p>}
      {state.notice&&!watch?.failed&&<p role="status">{renderNotice(state.notice)}</p>}{state.busy&&<p role="status">{t("Reading sticker packs…")}</p>}
      {state.selected?<section aria-label={t("Opened sticker pack")}>
        <button type="button" ref={backButton} onClick={()=>{invalidated();session.back();render(value=>value+1);}}>{t("Back to installed packs")}</button>
        <PackObservations pack={state.detail?.pack??state.selected}/>
        {state.detail&&<>
          {send&&state.detail.sendContext===null&&<p>{t("Sending is unavailable for these sticker observations and destination.")}</p>}
          {state.detail.items.length===0&&<p>{t("No sticker observations were returned.")}</p>}
          <ul className="sticker-choice-list" aria-label={t("Pack sticker observations")}>{state.detail.items.slice(0,state.shown).map(row=><li key={row.stickerId}>
            <ObservedSticker item={row}/>{canPreview&&stickerProof(state.detail?.previewContext)&&<button type="button" disabled={disabled||state.stale||image.busy} onClick={event=>loadPreview(row,event.currentTarget)}>{t("Load static preview")}</button>}
            {send&&stickerProof(state.detail?.sendContext)&&<button type="button" disabled={disabled||state.stale||send.busy||!send.available} onClick={()=>choose(row)}>{t("Send this sticker")}</button>}
          </li>)}</ul><p>{t("Only a bounded prefix is shown. Other stickers may exist.")}</p>
        </>}
      </section>:state.list&&<><ul className="sticker-choice-list" aria-label={t("Installed sticker pack observations")}>{state.list.items.slice(0,state.packShown).map(pack=><li key={pack.packId}>
        <PackObservations pack={pack}/>{stickerProof(state.list?.packContext)&&<button type="button" disabled={disabled} onClick={()=>open(pack)}>{t("Open sticker pack")}</button>}
      </li>)}</ul>{state.list.items.length===0&&<p>{t("No installed pack observations were returned.")}</p>}
        {state.list.packContext===null&&<p>{t("These pack observations are read-only. Opening is unavailable.")}</p>}
        <p>{t("Only a bounded prefix is shown. Other packs may exist.")}</p></>}
      {(image.item||image.notice)&&<section className="sticker-static-preview" aria-labelledby={previewHeading}><h3 id={previewHeading}>{t("Static sticker preview")}</h3>
        {image.item&&<ObservedSticker item={image.item}/>} {image.busy&&<p role="status">{t("Loading static preview…")}</p>}{image.notice&&<p role="status">{renderNotice(image.notice)}</p>}
        {image.descriptor&&image.source&&<><p>{attachmentBytes(image.descriptor.byteLength,locale)}</p><img ref={retainImage} src={image.source} alt={t("Static sticker preview")} onError={()=>{clearImage();preview.decodeFailed();}}/></>}
        <button type="button" onClick={closePreview}>{t("Close preview")}</button></section>}
      {image.busy&&!image.item&&<p role="status">{t("A media preview is still opening. Wait for it to finish.")}</p>}{send?.content}
    </div><footer><button type="button" onClick={close}>{t("Close stickers")}</button>
      {state.selected?<><button type="button" disabled={disabled} onClick={()=>open(state.selected!)}>{t("Refresh opened pack")}</button>
        {state.detail&&state.shown<state.detail.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.more();render(value=>value+1);}}>{t("Show more observed stickers")}</button>}</>:
        <><button type="button" disabled={disabled} onClick={()=>{invalidated();void controller?.run(()=>session.read());}}>{t(state.list?"Refresh installed packs":"Read installed packs")}</button>
          {state.list&&state.packShown<state.list.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.morePacks();render(value=>value+1);}}>{t("Show more observed packs")}</button>}</>}
    </footer>
  </dialog>;
}
