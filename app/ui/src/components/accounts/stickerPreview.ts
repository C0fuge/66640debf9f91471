import type { CachedMediaDescriptor,CachedMediaSource,CoreClient,StickerChoice } from "../../core";
import { disposeMediaResource } from "../../core/mediaSource";
import { cachedMediaWork,type StickerThumbnailTarget,type StickerClipTarget } from "../thread/cachedMedia";
import { failureCode } from "../thread/shared";

// One inline selected image or explicitly requested ordinary VIDEO; shared actual open/source admission with History.
// A sticker media request is never converted to a History row or media selection.
export function stickerPreview(client:CoreClient){
  const work=cachedMediaWork(client),listeners=new Set<()=>void>(),changed=()=>listeners.forEach(listener=>listener());
  let epoch=0,item:StickerChoice|null=null,descriptor:CachedMediaDescriptor|null=null,resource:CachedMediaSource|null=null;
  let purpose:"stickerThumbnail"|"stickerClip"="stickerThumbnail";
  let closeSession:(()=>Promise<void>)|null=null,notice="",opening=false;
  // The caller detaches the image/video decoder BEFORE invalidate/decodeFailed disposes it.
  function clear(reason="",forget=true){++epoch;const previous=resource,close=closeSession;resource=null;descriptor=null;closeSession=null;notice=reason;if(forget)item=null;
    changed();disposeMediaResource(previous);if(close)void close();}
  return {snapshot:()=>({item,purpose,descriptor,source:resource?.url??null,notice,busy:opening||work.busy()}),
    subscribe(listener:()=>void){listeners.add(listener);const stop=work.subscribe(listener);return()=>{listeners.delete(listener);stop();};},
    invalidate:clear,decodeFailed(){clear(purpose==="stickerClip"?"This video sticker cannot be played by this app.":"This static preview cannot be displayed by this app.",false);},
    async open(target:StickerThumbnailTarget|StickerClipTarget,selected:StickerChoice,current:()=>boolean){
      if(opening||work.busy()||!current()||target.stickerId!==selected.stickerId||target.purpose==="stickerClip"&&selected.format!=="video")return;
      clear();purpose=target.purpose;const original=++epoch;item=structuredClone(selected);opening=true;changed();const active=()=>original===epoch&&current();
      try{const opened=await work.open(Object.freeze({...target}),active,close=>{closeSession=close;});if(opened===null)return;
        if(!active()){disposeMediaResource(opened.resource);await opened.close();return;}
        descriptor=opened.descriptor;resource=opened.resource;closeSession=opened.close;
      }catch(cause){if(!active())return;closeSession=null;
        switch(failureCode(cause)){
          case "conflict":notice="This sticker observation changed or a media preview is busy. Read stickers again before another preview.";break;
          case "unsupported":notice=purpose==="stickerClip"?"Video playback is unavailable for this sticker or platform.":"A static preview is unavailable for this sticker or platform.";break;
          case "not_found":notice=purpose==="stickerClip"?"No video was returned for this sticker.":"No static preview was returned for this sticker.";break;
          default:notice=purpose==="stickerClip"?"Could not load this video sticker.":"Could not load this static sticker preview.";
        }
      }finally{opening=false;changed();}
    },
  };
}
