import type { CoreClient } from "../../core";
// Reciprocal negative admission only; this is never native document authority.
const clients=new WeakMap<CoreClient,ReturnType<typeof createLane>>();
export function stickerWriteLane(client:CoreClient){let lane=clients.get(client);if(!lane){lane=createLane();clients.set(client,lane);}return lane;}
function createLane(){
  const pending=new Set<string>(),listeners=new Set<(id:string)=>void>(),changed=(id:string)=>listeners.forEach(listener=>listener(id));
  return {busy:(id:string)=>pending.has(id),subscribe(listener:(id:string)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    enter(id:string){if(pending.has(id)||pending.size>=4)return null;pending.add(id);changed(id);let live=true;
      return()=>{if(live){live=false;pending.delete(id);changed(id);}};
    },
  };
}
