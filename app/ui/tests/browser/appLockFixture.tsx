// Disposable renderer-only fixture: no sockets, Core, storage, sessions or keyring.
import { useState } from "react";
import { createRoot } from "react-dom/client";
import { createPortal } from "react-dom";
import { AppLockBoundary,AppLockButton } from "../../src/components/AppLock";
import type { AppLockState,CoreChange,CoreClient } from "../../src/core";
import "../../src/styles.css";
let state:AppLockState={configured:true,locked:true,idleSeconds:60,retryAfterMs:0};
let code="2468";
const listeners=new Set<(change:CoreChange)=>void>();
const view=()=>({...state});
const publish=()=>listeners.forEach(listener=>listener({kind:"appLockChanged"}));
const client={
  subscribe:async(listener:(change:CoreChange)=>void)=>{listeners.add(listener);return()=>{listeners.delete(listener);};},
  getAppLock:async()=>view(),appLockActivity:async()=>view(),
  lockApp:async()=>{state.locked=state.configured;publish();return view();},
  unlockApp:async({passcode}:{passcode:string})=>{if(passcode===code){state.locked=false;publish();}return view();},
  configureAppLock:async({existingPasscode,passcode,idleSeconds}:{existingPasscode:string|null;passcode:string|null;idleSeconds:number})=>{
    if(state.locked||state.configured&&existingPasscode!==code)throw Error("Synthetic refusal");
    code=passcode??"";state={configured:passcode!==null,locked:false,idleSeconds,retryAfterMs:0};publish();return view();
  },
} as unknown as CoreClient;
function PrivateProbe(){
  const [draft,setDraft]=useState("");
  return <section data-private-surface><h1>Synthetic private application</h1><AppLockButton/>
    <label>Draft<textarea value={draft} onChange={event=>setDraft(event.target.value)}/></label>
    {createPortal(<aside data-private-portal>Synthetic profile and media preview<video/></aside>,document.body)}
  </section>;
}
createRoot(document.getElementById("root")!).render(<AppLockBoundary client={client}><PrivateProbe/></AppLockBoundary>);
