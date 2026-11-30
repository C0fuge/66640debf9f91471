import { useCallback,useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary,StickerChoice,StickerPackSummary } from "../../core";
import { useLocale } from "../../i18n";
import { ObservedSticker,type StickerSendPanel } from "./stickerPresentation";
import { stickerCapability,stickerProof,stickerWork,type StickerPackIntent,type StickerResult } from "./stickerChoices";
import { stickerPacks,validStickerPackQuery,type AssociatedPackSelection } from "./stickerPacks";
import { watchStickerCatalog } from "./stickerCatalogReads";
import { stickerPreview } from "./stickerPreview";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { StickerPreviewSection } from "./StickerPreviewSection";
import { sendTargetKey } from "../composer/stickerSends";
import "./stickers.css";
export function packsAvailable(account:AccountSummary,plugin:PluginSummary){return account.enabled&&account.phase==="running"&&account.state==="connected"&&!account.reconnecting&&plugin.phase==="running"
  &&(stickerCapability(plugin,"stickers")||stickerCapability(plugin,"stickers.search"));}
function PackObservations({pack}:{pack:StickerPackSummary}){
  const {t,formatNumber}=useLocale();return <><h3 dir="auto">{pack.title||t("Sticker pack name unavailable")}</h3>
    {pack.shortName!==null&&<p dir="auto">{pack.shortName}</p>}
    {pack.count!==null&&<p>{t("Observed sticker count: {count}",{count:formatNumber(BigInt(pack.count))})}</p>}
    {pack.installed!==null&&<p>{t(pack.installed?"Observed as installed":"Observed as not installed")}</p>}</>;
}
export function StickerPacksPanel({client,account,plugin,available,close,send,choice}:{client:CoreClient;account:AccountSummary;plugin:PluginSummary;available:boolean;close:()=>void;send?:StickerSendPanel;choice?:AssociatedPackSelection}){
  const {t,renderNotice,locale}=useLocale(),heading=useId(),previewHeading=useId(),queryId=useId(),dialog=useRef<HTMLDialogElement>(null),backButton=useRef<HTMLButtonElement>(null),[,render]=useState(0);
  const [confirmation,setConfirmation]=useState<{intent:Readonly<StickerPackIntent>;pack:StickerPackSummary;current:()=>boolean}|null>(null),[result,setResult]=useState<StickerResult|null>(null),managerEpoch=useRef(0),confirmGroup=useRef<HTMLElement>(null),cancel=useRef<HTMLButtonElement>(null);
  const targetKey=send?sendTargetKey(send.target):null,session=useMemo(()=>stickerPacks(client,account.accountId,send?structuredClone(send.target):undefined,choice),[client,account.accountId,targetKey,choice]);
  const preview=useMemo(()=>stickerPreview(client),[client,account.accountId]),image=preview.snapshot(),previewOpener=useRef<HTMLButtonElement|null>(null);
  const player=useMemo(()=>cachedMediaPlayer(()=>preview.snapshot().source),[preview]),{clear:clearImage}=player;
  const clearPreview=useCallback(()=>{clearImage();preview.invalidate();},[clearImage,preview]);
  const invalidated=useCallback(()=>{clearPreview();setConfirmation(null);send?.invalidate();},[clearPreview,send?.invalidate]);
  const canRead=available&&stickerCapability(plugin,"stickers"),canPreview=canRead&&typeof client.openStickerThumbnail==="function"&&typeof client.cachedMediaSource==="function";
  const canClip=canRead&&typeof client.openStickerClip==="function"&&typeof client.cachedMediaSource==="function",clipAllowed=useRef(canClip);
  const canSearch=available&&stickerCapability(plugin,"stickers.search")&&typeof client.searchStickerPacks==="function";
  const canManage=canRead&&stickerCapability(plugin,"stickers.manage")&&typeof client.setStickerPackInstalled==="function",manageAllowed=useRef(canManage);
  const hardInvalidated=useCallback(()=>{++managerEpoch.current;setConfirmation(null);setResult(null);},[]);
  const allowed=useRef(canRead||canSearch),baseAllowed=useRef(canRead),searchAllowed=useRef(canSearch),previewAllowed=useRef(canPreview),watcher=useRef<{session:typeof session;controller:ReturnType<typeof watchStickerCatalog>}|null>(null);
  const controller=watcher.current?.session===session?watcher.current.controller:null,watch=controller?.snapshot(),state=session.snapshot(),catalog=state.viewKind==="search"?state.search:state.list,disabled=!watch?.watching||state.busy||stickerWork(client).writing(account.accountId),readDisabled=disabled||!canRead;
  useLayoutEffect(()=>{const hadBase=baseAllowed.current,hadSearch=searchAllowed.current,hadPreview=previewAllowed.current;allowed.current=canRead||canSearch;baseAllowed.current=canRead;searchAllowed.current=canSearch;previewAllowed.current=canPreview;
    if(hadPreview&&!canPreview&&canRead){invalidated();session.previous();render(value=>value+1);}if(hadBase&&!canRead||hadSearch&&!canSearch){hardInvalidated();invalidated();session.invalidate();render(value=>value+1);}
  },[canRead,canSearch,canPreview,session,invalidated,hardInvalidated]);
  useLayoutEffect(()=>{const was=clipAllowed.current;clipAllowed.current=canClip;if(was&&!canClip){invalidated();session.previous();render(value=>value+1);}},[canClip,invalidated,session]);
  useLayoutEffect(()=>{const was=manageAllowed.current;manageAllowed.current=canManage;if(was&&!canManage){hardInvalidated();invalidated();session.invalidate();render(value=>value+1);}},[canManage,hardInvalidated,invalidated,session]);
  useLayoutEffect(()=>{if(confirmation&&(!canManage||!confirmation.current()))setConfirmation(null);},[state.epoch,state.stale,canManage,confirmation]);
  useLayoutEffect(()=>{if(confirmation&&confirmGroup.current&&cancel.current&&confirmation.current()){confirmGroup.current.scrollIntoView({block:"nearest",behavior:"instant"});cancel.current.parentElement?.scrollIntoView({block:"nearest",behavior:"instant"});cancel.current.focus({preventScroll:true});}},[confirmation,locale]);
  useEffect(()=>{if(!confirmation)return;const body=dialog.current?.querySelector(".account-dialog-body");if(!body)return;const observer=new ResizeObserver(()=>{if(!confirmation.current()||!confirmGroup.current||!cancel.current)return;confirmGroup.current.scrollIntoView({block:"nearest",behavior:"instant"});cancel.current.parentElement?.scrollIntoView({block:"nearest",behavior:"instant"});});observer.observe(body);return()=>observer.disconnect();},[confirmation]);
  useLayoutEffect(()=>{if(state.stale)clearPreview();},[state.detailEpoch,state.stale,clearPreview]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>{clearPreview();element.close();};},[clearPreview]);
  useLayoutEffect(()=>{if(state.selected){backButton.current?.scrollIntoView({block:"nearest",behavior:"instant"});backButton.current?.focus({preventScroll:true});}},[state.selected]);
  useEffect(()=>preview.subscribe(()=>render(value=>value+1)),[preview]);
  useEffect(()=>{const next=watchStickerCatalog(client,account.accountId,session,()=>render(value=>value+1),()=>allowed.current,invalidated,true,hardInvalidated);watcher.current={session,controller:next};
    return()=>{next.dispose();if(watcher.current?.controller===next)watcher.current=null;};},[client,account.accountId,session,invalidated,hardInvalidated]);
  function current(row:StickerChoice,purpose:"preview"|"clip"|"send"){const original=purpose==="preview"?session.previewCurrent(row):purpose==="clip"?session.clipCurrent(row):session.sendCurrent(row);return()=>!!controller?.current()&&original();}
  function loadPreview(row:StickerChoice,opener:HTMLButtonElement){const proof=state.detail?.previewContext,active=current(row,"preview");
    if(readDisabled||!canPreview||image.busy||!stickerProof(proof)||!active())return;clearImage();previewOpener.current=opener;
    void preview.open({purpose:"stickerThumbnail",accountId:account.accountId,stickerId:row.stickerId,previewContext:proof},row,()=>previewAllowed.current&&active());
  }
  function loadClip(row:StickerChoice,opener:HTMLButtonElement){const proof=state.detail?.clipContext,active=current(row,"clip");
    if(readDisabled||!canClip||image.busy||row.format!=="video"||!stickerProof(proof)||!active())return;clearImage();previewOpener.current=opener;
    void preview.open({purpose:"stickerClip",accountId:account.accountId,stickerId:row.stickerId,clipContext:proof},row,()=>clipAllowed.current&&active());
  }
  function choose(row:StickerChoice){const proof=state.detail?.sendContext,active=current(row,"send");
    if(!send||readDisabled||send.busy||!send.available||!stickerProof(proof)||!active())return;
    setConfirmation(null);send.choose(row,proof,active,()=>{clearPreview();session.previous();render(value=>value+1);});
  }
  function closePreview(){clearPreview();if(previewOpener.current?.isConnected&&!previewOpener.current.disabled)previewOpener.current.focus();previewOpener.current=null;}
  function manage(){const value=state.detail,active=session.managementCurrent();if(readDisabled||!canManage||!controller?.current()||!active()||!value||!stickerProof(value.managementContext)||typeof value.pack.installed!=="boolean")return;
    send?.invalidate();setResult(null);setConfirmation({intent:Object.freeze({accountId:account.accountId,packId:value.pack.packId,managementContext:value.managementContext,installed:!value.pack.installed}),pack:structuredClone(value.pack),current:()=>!!controller?.current()&&active()});
  }
  async function submit(){const captured=confirmation;if(!captured||disabled||!canManage||!captured.current())return;const original=controller!.origin(),sourceOrigin=session.managementOrigin(),epoch=managerEpoch.current;
    setConfirmation(null);setResult(null);const active=()=>manageAllowed.current&&epoch===managerEpoch.current&&sourceOrigin()&&original();const outcome=await stickerWork(client).setPack(captured.intent,active);if(active()&&outcome)setResult(outcome);
  }
  function inspect(){invalidated();setResult(null);void controller?.run(()=>session.inspect());}
  function search(){if(!canSearch||disabled||!validStickerPackQuery(state.query))return;invalidated();setResult(null);void controller?.run(()=>session.search());}
  function readInstalled(){if(!canRead)return;invalidated();setResult(null);void controller?.run(()=>session.read());}
  function open(pack:StickerPackSummary){if(!canRead)return;invalidated();void controller?.run(()=>session.open(pack));}
  return <dialog ref={dialog} className="account-dialog sticker-choices-panel sticker-packs-panel" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t(state.viewKind==="choice"?"Associated pack":"Sticker packs")}</h2></header><div className="account-dialog-body">
      <p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p>
      <p>{t(send?"Images and videos load only when requested. Sending requires a separate explicit confirmation.":"Images and videos load only when requested. Stickers are not sent.")}</p>
      {stickerCapability(plugin,"stickers.search")&&<><div className="pack-sources" role="group" aria-label={t("Pack source")}>
        <button type="button" disabled={!canRead} aria-pressed={state.viewKind==="installed"} onClick={()=>{invalidated();setResult(null);session.chooseSource("installed");render(value=>value+1);}}>{t("Installed packs")}</button>
        <button type="button" disabled={!canSearch} aria-pressed={state.viewKind==="search"} onClick={()=>{invalidated();setResult(null);session.chooseSource("search");render(value=>value+1);}}>{t("Search results")}</button>
      </div><form className="pack-search-form" aria-label={t("Search packs")} onSubmit={event=>{event.preventDefault();search();}}>
        <label className="account-field" htmlFor={queryId}>{t("Pack search query")}<input id={queryId} type="search" autoComplete="off" spellCheck={false} value={state.query} disabled={!canSearch} onChange={event=>{invalidated();setResult(null);session.setQuery(event.currentTarget.value);render(value=>value+1);}}/></label>
        <button type="submit" disabled={disabled||!canSearch||!validStickerPackQuery(state.query)}>{t("Search packs")}</button>
        {state.query!==""&&!validStickerPackQuery(state.query)&&<p role="status">{t("Enter a nonempty pack query of at most 8192 UTF-8 bytes.")}</p>}
      </form></>}
      {!watch?.watching&&!watch?.failed&&<p role="status">{t("Watching account changes…")}</p>}
      {watch?.failed&&<p role="status">{t("Could not watch account changes. Close and reopen stickers.")}</p>}
      {state.notice&&!watch?.failed&&<p role="status">{renderNotice(state.notice)}</p>}{state.busy&&<p role="status">{t("Reading sticker packs…")}</p>}{stickerWork(client).writing(account.accountId)&&<p role="status">{t("A sticker write is still pending for this account.")}</p>}
      {state.viewKind==="choice"&&!state.selected&&<p>{t(state.associationUnavailable?"The associated pack is unavailable for this sticker observation.":"Read the selected sticker’s associated pack explicitly.")}</p>}
      {result&&<p role="status">{renderNotice(result.notice)}{result.kind==="refused"&&<> {t("Read installed packs before another change.")}</>}</p>}
      {state.selected?<section aria-label={t("Opened sticker pack")}>
        <button type="button" ref={backButton} onClick={()=>{invalidated();session.back();render(value=>value+1);}}>{t(state.viewKind==="choice"?"Back to selected sticker":state.viewKind==="search"?"Back to search results":"Back to installed packs")}</button>
        <PackObservations pack={state.detail?.pack??state.selected}/>
        {state.detail&&canManage&&stickerProof(state.detail.managementContext)&&typeof state.detail.pack.installed==="boolean"&&<button type="button" disabled={readDisabled||state.stale} onClick={manage}>{t(state.detail.pack.installed?"Remove this pack":"Install this pack")}</button>}
        {state.detail&&<>
          {send&&state.detail.sendContext===null&&<p>{t("Sending is unavailable for these sticker observations and destination.")}</p>}
          {state.detail.items.length===0&&<p>{t("No sticker observations were returned.")}</p>}
          <ul className="sticker-choice-list" aria-label={t("Pack sticker observations")}>{state.detail.items.slice(0,state.shown).map(row=><li key={row.stickerId}>
            <ObservedSticker item={row}/>{canPreview&&stickerProof(state.detail?.previewContext)&&<button type="button" disabled={readDisabled||state.stale||image.busy} onClick={event=>loadPreview(row,event.currentTarget)}>{t("Load static preview")}</button>}
            {row.format==="video"&&(canClip&&stickerProof(state.detail?.clipContext)?<button type="button" disabled={readDisabled||state.stale||image.busy} onClick={event=>loadClip(row,event.currentTarget)}>{t("Load video")}</button>:<p>{t("Video playback is unavailable for this sticker or platform.")}</p>)}
            {send&&stickerProof(state.detail?.sendContext)&&<button type="button" disabled={readDisabled||state.stale||send.busy||!send.available} onClick={()=>choose(row)}>{t("Send this sticker")}</button>}
          </li>)}</ul><p>{t("Only a bounded prefix is shown. Other stickers may exist.")}</p>
        </>}
      </section>:catalog&&<><ul className="sticker-choice-list" aria-label={t(state.viewKind==="search"?"Pack search observations":"Installed sticker pack observations")}>{catalog.items.slice(0,state.packShown).map(pack=><li key={pack.packId}>
        <PackObservations pack={pack}/>{stickerProof(catalog?.packContext)&&<button type="button" disabled={readDisabled} onClick={()=>open(pack)}>{t("Open sticker pack")}</button>}
      </li>)}</ul>{catalog.items.length===0&&<p>{t(state.viewKind==="search"?"No pack search observations were returned.":"No installed pack observations were returned.")}</p>}
        {catalog.packContext===null&&<p>{t("These pack observations are read-only. Opening is unavailable.")}</p>}
        <p>{t("Only a bounded prefix is shown. Other packs may exist.")}</p></>}
      <StickerPreviewSection key={image.source??"unloaded"} preview={preview} state={image} heading={previewHeading} player={player} close={closePreview}/>
      {image.busy&&!image.item&&<p role="status">{t("A media preview is still opening. Wait for it to finish.")}</p>}{send?.content}
      {confirmation&&<section ref={confirmGroup} className="sticker-confirmation sticker-pack-confirmation" role="group" aria-label={t("Confirm pack change")}>
        <h3>{t(confirmation.intent.installed?"Install this pack?":"Remove this pack?")}</h3><p dir="auto">{account.label||t("Selected account")} · {plugin.name||t("Messenger")}</p><p className="pack-confirmation-title" dir="auto">{confirmation.pack.title||t("Sticker pack name unavailable")}</p>
        {confirmation.intent.installed?<p className="pack-install-warning">{t("Telegram may archive older sticker packs when this pack is installed. This view cannot list affected packs.")}</p>:<p>{t("This requests removal of this pack from installed sticker packs.")}</p>}
        <div><button type="button" ref={cancel} onClick={()=>setConfirmation(null)}>{t("Cancel")}</button><button type="button" disabled={disabled||!canManage||!confirmation.current()} onClick={()=>void submit()}>{t("Confirm pack change")}</button></div>
      </section>}
    </div><footer><button type="button" onClick={close}>{t("Close stickers")}</button>
      {state.selected?<><button type="button" disabled={readDisabled||state.viewKind==="choice"&&!session.canInspect()} onClick={()=>state.viewKind==="choice"?inspect():open(state.selected!)}>{t("Refresh opened pack")}</button>
        {state.detail&&state.shown<state.detail.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.more();render(value=>value+1);}}>{t("Show more observed stickers")}</button>}</>:
        <>{state.viewKind==="choice"&&<button type="button" disabled={readDisabled||!session.canInspect()} onClick={inspect}>{t("Read selected pack")}</button>}<button type="button" disabled={readDisabled} onClick={readInstalled}>{t(state.list?"Refresh installed packs":"Read installed packs")}</button>
          {catalog&&state.packShown<catalog.items.length&&<button type="button" disabled={disabled} onClick={()=>{session.morePacks();render(value=>value+1);}}>{t("Show more observed packs")}</button>}</>}
    </footer>
  </dialog>;
}
