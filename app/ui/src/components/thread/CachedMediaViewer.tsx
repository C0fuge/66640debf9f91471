import { useCallback,useEffect,useId,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { CoreClient } from "../../core";
import { useLocale } from "../../i18n";
import { attachmentBytes } from "./AttachmentSummary";
import { cachedMediaView,type CachedMediaTarget } from "./cachedMedia";
import "./cached-media.css";

export function CachedMediaViewer({client,target,available,close}: {client:CoreClient;target:CachedMediaTarget;available:boolean;close:()=>void}){
  const {t,renderNotice,locale}=useLocale(),heading=useId(),dialog=useRef<HTMLDialogElement>(null);
  const player=useRef<HTMLImageElement|HTMLMediaElement|null>(null),allowed=useRef(available);
  const controller=useMemo(()=>cachedMediaView(client,target),[client,target]);
  const [,render]=useState(0),[watching,setWatching]=useState(false);
  const state=controller.snapshot();
  const clearPlayer=useCallback(()=>{const element=player.current;if(!element)return;
    if(element instanceof HTMLMediaElement){element.pause();element.removeAttribute("src");element.load();}else element.removeAttribute("src");},[]);
  const retainPlayer=useCallback((element:HTMLImageElement|HTMLMediaElement|null)=>{if(element===null)clearPlayer();player.current=element;},[clearPlayer]);
  useLayoutEffect(()=>{allowed.current=available;if(!available){clearPlayer();controller.invalidate("This saved attachment changed. Close the viewer and open it again.");}},[available,controller]);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>{clearPlayer();element.close();};},[]);
  useEffect(()=>controller.subscribe(()=>render(value=>value+1)),[controller]);
  useEffect(()=>{
    let disposed=false,invalidated=false,stop:(()=>void)|undefined;setWatching(false);
    void(async()=>{try{
      const unsubscribe=await client.subscribe(change=>{
        // Account/run events alone do not revoke offline cached ownership. The
        // App observes actual original-owner revocation, and checks each byte
        // response; parent observed target changes also clear this source.
        if(!disposed&&(change.kind==="reset"||change.kind==="storageUnavailable")){
          invalidated=true;
          clearPlayer();controller.invalidate("The cached viewer is no longer available. Close it and open the attachment again.");
        }
      });
      if(disposed){unsubscribe();return;}stop=unsubscribe;setWatching(true);
      if(!invalidated&&allowed.current)await controller.open(()=>!disposed&&allowed.current);
    }catch{if(!disposed)controller.invalidate("Could not watch the cached viewer. Close it and open the attachment again.");}})();
    return()=>{disposed=true;stop?.();clearPlayer();controller.invalidate();};
  },[client,controller]);
  function failed(){clearPlayer();controller.decodeFailed();}
  const descriptor=state.descriptor,source=state.source;
  return <dialog ref={dialog} className="cached-media-viewer" aria-labelledby={heading} onCancel={event=>{event.preventDefault();close();}}>
    <header><h2 id={heading}>{t("Saved attachment")}</h2></header><div className="cached-media-body">
      {target.name&&<p className="cached-media-name" dir="auto">{target.name}</p>}
      {!watching&&!state.notice&&<p role="status">{t("Preparing the cached viewer…")}</p>}
      {state.busy&&<p role="status">{t("Opening saved attachment…")}</p>}
      {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
      {descriptor&&source&&<>
        <p>{t(descriptor.kind==="image"?"Saved image":descriptor.kind==="audio"?"Saved audio":"Saved video")} · {attachmentBytes(descriptor.byteLength,locale)}</p>
        {descriptor.kind==="image"?<img ref={retainPlayer} src={source} alt={t("Saved image")} onError={failed}/>
          :descriptor.kind==="audio"?<audio ref={retainPlayer} src={source} controls preload="metadata" autoPlay={false} aria-label={t("Saved audio")} onError={failed}/>
          :<video ref={retainPlayer} src={source} controls preload="metadata" autoPlay={false} playsInline aria-label={t("Saved video")} onError={failed}/>}
      </>}
    </div><footer><button type="button" autoFocus onClick={close}>{t("Close viewer")}</button></footer>
  </dialog>;
}
