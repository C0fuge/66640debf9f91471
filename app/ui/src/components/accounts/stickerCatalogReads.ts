import type { CoreClient } from "../../core";
import { stickerWork } from "./stickerChoices";
// Negative admission only. A discarded component never releases an actual read.
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createReads>>();
export function stickerCatalogReads(client:CoreClient){let work=ledgers.get(client);if(!work){work=createReads();ledgers.set(client,work);}return work;}
function createReads(){
  const pending=new Set<string>(),listeners=new Set<()=>void>(),changed=()=>listeners.forEach(listener=>listener());
  return {busy:(id:string)=>pending.has(id),subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    async run<T>(id:string,read:()=>Promise<T>,current:()=>boolean):Promise<T|null>{
      if(pending.has(id)||!current())return null;if(pending.size>=4)throw {code:"conflict"};
      pending.add(id);changed();try{return await read();}finally{pending.delete(id);changed();}
    },
  };
}
export function watchStickerCatalog(client:CoreClient,accountId:string,session:{invalidate:()=>void;favoriteChanged?:()=>void},changed:()=>void,
  available:()=>boolean,invalidated:()=>void=()=>{},favoriteSensitive=false,hardInvalidated:()=>void=()=>{}){
  let disposed=false,watching=false,failed=false,origin=0,stop:(()=>void)|undefined;
  const unwork=stickerCatalogReads(client).subscribe(changed);
  const unfavorite=favoriteSensitive?stickerWork(client).subscribe((id,write)=>{if(!disposed&&id===accountId){if(write){invalidated();if(session.favoriteChanged)session.favoriteChanged();else session.invalidate();}changed();}}):()=>{};
  void(async()=>{try{const unsubscribe=await client.subscribe(change=>{
    if(!disposed&&(change.kind==="reset"||change.kind==="inventory"||change.kind==="storageUnavailable"||change.kind==="account"&&change.accountId===accountId)){
      ++origin;hardInvalidated();invalidated();session.invalidate();changed();
    }
  });if(disposed){unsubscribe();return;}stop=unsubscribe;watching=true;changed();}
  catch{if(!disposed){failed=true;hardInvalidated();session.invalidate();changed();}}})();
  return {snapshot:()=>({watching,failed}),origin(){const captured=origin;return()=>!disposed&&watching&&available()&&captured===origin;},current:()=>!disposed&&watching&&available(),
    async run(read:()=>Promise<void>){if(disposed||!watching||!available())return;const pending=read();changed();await pending;changed();},
    dispose(){++origin;hardInvalidated();disposed=true;watching=false;invalidated();session.invalidate();stop?.();unwork();unfavorite();},
  };
}
