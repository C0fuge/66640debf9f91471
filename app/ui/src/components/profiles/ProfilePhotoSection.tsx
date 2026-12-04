import { useEffect,useImperativeHandle,useLayoutEffect,useMemo,useRef,useState,type Ref } from "react";
import type { CoreClient } from "../../core";
import { photoContext,photoUserId } from "../../core/profilePhotos";
import { useLocale } from "../../i18n";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import { profilePhoto } from "./profilePhoto";
export interface ProfilePhotoHandle {close():boolean;invalidate():void}
export function ProfilePhotoSection({ref,client,accountId,userId,accountLabel,userLabel,context,fresh,current}:{
  ref?:Ref<ProfilePhotoHandle>;client:CoreClient;accountId:string;userId:string;accountLabel:string;userLabel:string;context:string|null;fresh:boolean;current:()=>boolean;
}){
  const {t,renderNotice}=useLocale(),button=useRef<HTMLButtonElement>(null),restoreFocus=useRef(false),[,render]=useState(0);
  const identity=JSON.stringify([accountId,userId,context]);
  const photo=useMemo(()=>profilePhoto(client),[client,identity]),player=useMemo(()=>cachedMediaPlayer(()=>photo.snapshot().source),[photo]);
  const allowed=fresh&&photoContext(context)&&photoUserId(userId)&&typeof client.cachedMediaSource==="function";
  const admission=useRef({allowed,current});
  // Revoke the old predicate synchronously with a changed prop. Byte authority is
  // independently checked by App; this also fences adapter/source late results.
  admission.current={allowed,current};
  const state=photo.snapshot();
  function clear(){const active=photo.snapshot().requested;restoreFocus.current=active;player.clear();photo.invalidate();return active;}
  useImperativeHandle(ref,()=>({close:clear,invalidate(){player.clear();photo.invalidate();}}),[photo,player]);
  useLayoutEffect(()=>{if(!allowed){player.clear();photo.invalidate();}},[allowed,photo,player]);
  useLayoutEffect(()=>{if(restoreFocus.current&&allowed&&!state.requested&&!state.busy){restoreFocus.current=false;button.current?.focus();}},[allowed,state.requested,state.busy]);
  useEffect(()=>{const stop=photo.subscribe(()=>render(value=>value+1));return()=>{player.clear();photo.invalidate();stop();};},[photo,player]);
  function open(){const captured=admission.current;if(!captured.allowed||context===null)return;
    const valid=()=>admission.current.allowed&&captured.current();
    void photo.open({purpose:"profilePhoto",accountId,userId,photoContext:context},valid);
  }
  if(!allowed)return null;
  const failed=()=>{if(!state.source||state.source!==photo.snapshot().source)return;player.clear();photo.decodeFailed();};
  return <section className="profile-photo" aria-label={t("Profile photo")}>
    <button ref={button} type="button" disabled={state.busy||state.requested} onClick={open}>{t("View profile photo")}</button>
    {state.requested&&<div className="profile-photo-view">
      <p className="profile-context" dir="auto">{accountLabel} · {userLabel}</p>
      {state.busy&&<p role="status">{t("Loading profile photo…")}</p>}
      {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
      {state.source&&<img key={state.source} ref={player.retain} src={state.source} alt={t("Profile photo returned for this request")} onError={failed}/>}
      <button type="button" onClick={clear}>{t("Close photo")}</button>
    </div>}
  </section>;
}
