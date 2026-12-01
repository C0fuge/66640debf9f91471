import type { CoreClient } from "../core";

// Native chats.get, settings, metadata, slow-mode, link, permissions, contact choices and member invitations and member bans replace the same original
// metadata authority. Keep one actual UI admission per account across panels.
const ledgers=new WeakMap<CoreClient,ReturnType<typeof createWork>>();
function createWork(){
  const pending=new Set<string>(),listeners=new Set<(accountId:string)=>void>(),invalidators=new Set<(accountId:string)=>void>();
  const notify=(accountId:string)=>listeners.forEach(listener=>listener(accountId));
  return {busy:(accountId:string)=>pending.has(accountId),
    subscribe(listener:(accountId:string)=>void){listeners.add(listener);return()=>{listeners.delete(listener);};},
    watchView(listener:(accountId:string)=>void){invalidators.add(listener);return()=>{invalidators.delete(listener);};},
    async run<T>(accountId:string,call:()=>Promise<T>):Promise<T>{
      if(pending.has(accountId)||pending.size>=4)throw {code:"conflict"};
      pending.add(accountId);invalidators.forEach(listener=>listener(accountId));notify(accountId);
      try{return await call();}finally{pending.delete(accountId);notify(accountId);}
    },
  };
}
export function chatSettingsWork(client:CoreClient){let value=ledgers.get(client);if(!value){value=createWork();ledgers.set(client,value);}return value;}
