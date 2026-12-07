import { useLayoutEffect, useRef, useState } from "react";
import type { CachedMediaSource, CoreClient, OrdinaryReactionKey, ThreadKey } from "../../core";
import {
  cachedMediaToken, disposeMediaResource, reactionAnimationMime, readCachedAnimation,
  validMediaResource, validReactionEffectDescriptor,
} from "../../core/mediaSource";
import { isObject } from "../../core/adapters/client";
import { TgsPlayer } from "./TgsPlayer";
import { useLocale } from "../../i18n";

export interface EffectTarget {thread:ThreadKey;messageId:string;sessionId:string;contextToken:string;key:OrdinaryReactionKey}

export function ReactionEffect({client, target, available, close}: {
  client:CoreClient; target:EffectTarget; available:boolean; close:()=>void;
}) {
  const {t,renderNotice}=useLocale();
  const [animation,setAnimation]=useState<{data:unknown}|null>(null);
  const [notice,setNotice]=useState("Opening the Telegram reaction effect…");
  const revoke=useRef<()=>void>(()=>{});
  useLayoutEffect(() => {
    let active=available;
    let sessionId:string|undefined;
    let resource:CachedMediaSource|undefined;
    function clear() {
      active=false;
      disposeMediaResource(resource);
      if(sessionId) void client.closeCachedMedia({sessionId}).catch(()=>{});
      sessionId=undefined;
    }
    revoke.current=clear;
    setAnimation(null);
    setNotice("Opening the Telegram reaction effect…");
    void (async()=>{
      try {
        if(!active||!client.openMessageReactionEffect||!client.cachedMediaSource) return;
        const descriptor=await client.openMessageReactionEffect(structuredClone(target));
        if(isObject(descriptor)&&cachedMediaToken(descriptor.sessionId)) sessionId=descriptor.sessionId;
        if(!active){clear();return;}
        if(!validReactionEffectDescriptor(descriptor)) throw Error();
        resource=await client.cachedMediaSource(descriptor);
        if(!active){clear();return;}
        if(!validMediaResource(resource,descriptor)) throw Error();
        const data=await readCachedAnimation(resource,reactionAnimationMime);
        if(!active){clear();return;}
        setAnimation({data});
        setNotice("");
      } catch {
        const current=active;
        clear();
        if(current) setNotice("This Telegram reaction effect is unavailable or uses an unsupported format.");
      }
    })();
    return clear;
  },[client,target,available]);

  function failed() {
    revoke.current();
    setAnimation(null);
    setNotice("This Telegram reaction effect uses an unsupported format.");
  }
  return <section className="reaction-effect" aria-label={t("Telegram reaction effect")}>
    <h3>{t("Telegram reaction effect")}</h3>
    <p>{t("Message")} <bdi>{target.messageId}</bdi> · <bdi>{target.key.kind==="emoji"?target.key.emoji:target.key.id}</bdi></p>
    {notice&&available&&<p role="status">{renderNotice(notice)}</p>}
    {animation&&available&&<TgsPlayer data={animation.data} label={t("Telegram reaction effect")} onError={failed}/>}
    <button type="button" onClick={()=>{revoke.current();close();}}>{t("Close effect")}</button>
  </section>;
}
