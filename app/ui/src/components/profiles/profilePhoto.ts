import type { CachedMediaDescriptor,CachedMediaSource,CoreClient } from "../../core";
import { disposeMediaResource } from "../../core/mediaSource";
import { photoContext,photoUserId } from "../../core/profilePhotos";
import { cachedMediaWork,type ProfilePhotoTarget } from "../thread/cachedMedia";
import { failureCode } from "../thread/shared";

// Human waiting retains only the original card proof. Actual open + source work
// shares the same client-wide lane as History and sticker media.
export function profilePhoto(client:CoreClient){
  const work=cachedMediaWork(client),listeners=new Set<()=>void>(),changed=()=>listeners.forEach(listener=>listener());
  let epoch=0,requested=false,opening=false,notice="",descriptor:CachedMediaDescriptor|null=null,resource:CachedMediaSource|null=null;
  let closeSession:(()=>Promise<void>)|null=null;
  function clear(reason=""){++epoch;requested=false;const previous=resource,close=closeSession;resource=null;descriptor=null;closeSession=null;notice=reason;
    changed();disposeMediaResource(previous);if(close)void close();}
  return {snapshot:()=>({requested,descriptor,source:resource?.url??null,notice,busy:opening||work.busy()}),
    subscribe(listener:()=>void){listeners.add(listener);const stop=work.subscribe(listener);return()=>{listeners.delete(listener);stop();};},
    invalidate:clear,decodeFailed(){clear("This profile photo cannot be displayed by this app.");requested=true;changed();},
    async open(input:ProfilePhotoTarget,current:()=>boolean){
      if(opening||work.busy()||requested||typeof client.cachedMediaSource!=="function"||!photoContext(input.photoContext)||!photoUserId(input.userId)||!current())return;
      const target=Object.freeze({...input}),original=++epoch;requested=true;opening=true;notice="";changed();const active=()=>original===epoch&&current();
      try{const opened=await work.open(target,active,close=>{closeSession=close;},()=>{if(active()){notice="No photo was returned for this request.";changed();}});
        if(opened===null)return;
        if(!active()){disposeMediaResource(opened.resource);await opened.close();return;}
        descriptor=opened.descriptor;resource=opened.resource;closeSession=opened.close;
      }catch(cause){if(!active())return;closeSession=null;
        switch(failureCode(cause)){
          case "conflict":notice="This profile observation changed or a media view is busy. Read the profile again before viewing a photo.";break;
          case "unsupported":notice="A profile photo is unavailable for this user or platform.";break;
          default:notice="Could not load a profile photo for this request.";
        }
      }finally{opening=false;changed();}
    },
  };
}
