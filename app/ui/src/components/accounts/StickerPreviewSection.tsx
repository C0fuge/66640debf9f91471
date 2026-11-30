import { useState } from "react";
import { useLocale } from "../../i18n";
import { attachmentBytes } from "../thread/AttachmentSummary";
import { ObservedSticker } from "./stickerPresentation";
import type { stickerPreview } from "./stickerPreview";
import type { cachedMediaPlayer } from "../thread/cachedMediaPlayer";

type Preview=ReturnType<typeof stickerPreview>;
export function StickerPreviewSection({preview,state,heading,player,close}:{preview:Preview;state:ReturnType<Preview["snapshot"]>;heading:string;player:ReturnType<typeof cachedMediaPlayer>;close:()=>void}){
  const {t,renderNotice,locale}=useLocale(),[loop,setLoop]=useState(false),video=state.purpose==="stickerClip";
  if(!state.item&&!state.notice)return null;
  const failed=()=>{if(!state.source||state.source!==preview.snapshot().source)return;player.clear();preview.decodeFailed();};
  return <section className={video?"sticker-static-preview sticker-video-preview":"sticker-static-preview"} aria-labelledby={heading}>
    <h3 id={heading}>{t(video?"Video sticker playback":"Static sticker preview")}</h3>{state.item&&<ObservedSticker item={state.item}/>}
    {state.busy&&<p role="status">{t(video?"Loading video sticker…":"Loading static preview…")}</p>}
    {state.notice&&<p role="status">{renderNotice(state.notice)}</p>}
    {state.descriptor&&state.source&&<><p>{attachmentBytes(state.descriptor.byteLength,locale)}</p>
      {video?<><video key={state.source} ref={player.retain} src={state.source} controls preload="metadata" loop={loop} aria-label={t("Video sticker playback")} onError={failed}/>
        <label className="sticker-loop"><input type="checkbox" checked={loop} onChange={event=>setLoop(event.currentTarget.checked)}/>{t("Loop video")}</label></>
        :<img key={state.source} ref={player.retain} src={state.source} alt={t("Static sticker preview")} onError={failed}/>}</>}
    <button type="button" onClick={close}>{t("Close preview")}</button>
  </section>;
}
