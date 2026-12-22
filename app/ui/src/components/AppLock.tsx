import { LockKeyhole } from "lucide-react";
import { createContext,useCallback,useContext,useEffect,useLayoutEffect,useRef,useState,type ReactNode } from "react";
import type { AppLockState,CoreClient } from "../core";
import { useLocale } from "../i18n";
import { idleDelays,lockSupport,validLockState } from "../core/appLock";
import "./appLock.css";

interface LockContext { state:AppLockState; client:CoreClient; lock:()=>void; update:(state:AppLockState)=>void }
const Context=createContext<LockContext|null>(null);

export function useAppLockConfigured() {
  return useContext(Context)?.state.configured === true;
}

/** The entire private tree (including preferences, portals, players, drafts,
 * profiles and auth forms) is discarded on lock or loss of lock authority. */
export function AppLockBoundary({client,children}:{client:CoreClient;children:ReactNode}) {
  const support=lockSupport(client);
  const [state,setState]=useState<AppLockState|null>(null);
  const [failed,setFailed]=useState(false);
  const [connection,setConnection]=useState(0);
  const generation=useRef(0);
  const live=useRef(false);
  const watching=useRef(false);
  const adopt=useCallback((value:AppLockState)=>{
    if(!validLockState(value))throw Error("Invalid lock state");
    if(live.current){setState(value);setFailed(false);}
  },[]);
  const refresh=useCallback(async()=>{
    if(!watching.current)return;
    const request=++generation.current;
    try {const value=await client.getAppLock!({});if(live.current&&request===generation.current)adopt(value);}
    catch {if(live.current&&request===generation.current){setState(null);setFailed(true);}}
  },[client,adopt]);
  const lock=useCallback(()=>{
    ++generation.current;setState(null);setFailed(false);
    // Hide private surfaces before awaiting Core's admission drain.
    void client.lockApp!({}).then(()=>refresh()).catch(()=>{if(live.current)setFailed(true);});
  },[client,refresh]);
  useEffect(()=>{
    if(support!=="complete")return;
    live.current=true;
    let subscribed=true,stop:(()=>void)|undefined;
    void client.subscribe(change=>{
      if(change.kind==="appLockChanged"||change.kind==="reset") {
        ++generation.current;setState(null);void refresh();
      }
    }).then(value=>{
      if(subscribed){stop=value;watching.current=true;void refresh();}
      else value();
    }).catch(()=>{if(subscribed){setState(null);setFailed(true);}});
    const visibility=()=>{if(document.visibilityState==="visible")void refresh();};
    document.addEventListener("visibilitychange",visibility);
    return ()=>{subscribed=false;watching.current=false;live.current=false;++generation.current;stop?.();document.removeEventListener("visibilitychange",visibility);};
  },[client,connection,refresh,support]);
  useEffect(()=>{
    if(support!=="complete"||!state||state.locked||!state.configured)return;
    let last=0;
    const activity=(event:Event)=>{
      if(!event.isTrusted)return;
      if(event instanceof KeyboardEvent&&event.ctrlKey&&event.key.toLowerCase()==="l") {event.preventDefault();event.stopPropagation();lock();return;}
      if(Date.now()-last<5000)return;
      last=Date.now();const request=generation.current;
      void client.appLockActivity!({}).then(value=>{
        if(request===generation.current&&(!validLockState(value)||value.locked)){setState(null);void refresh();}
      }).catch(()=>{setState(null);setFailed(true);});
    };
    const events=["keydown","pointerdown","pointermove","wheel","touchstart"];
    for(const name of events)window.addEventListener(name,activity,true);
    // A disconnected renderer must fail closed even if it missed an event.
    const timer=setInterval(()=>{void refresh();},5000);
    return ()=>{for(const name of events)window.removeEventListener(name,activity,true);clearInterval(timer);};
  },[client,state?.configured,state?.locked,lock,refresh]);
  if(support==="absent")return <>{children}</>;
  if(support!=="complete"||!state)return <main className="app-lock-screen"><section className="app-lock-card"><h1>Contact Hub</h1><p role="status">{failed||support==="incomplete"?"Could not verify application lock.":"Checking application lock…"}</p>{support==="complete"&&<button type="button" onClick={()=>{if(watching.current)void refresh();else setConnection(value=>value+1);}}>Retry</button>}</section></main>;
  if(state.locked)return <Unlock key="locked" client={client} state={state} update={value=>{++generation.current;adopt(value);}}/>;
  return <Context.Provider value={{state,client,lock,update:value=>{++generation.current;adopt(value);}}}>{children}</Context.Provider>;
}
function Unlock({client,state,update}:{client:CoreClient;state:AppLockState;update:(value:AppLockState)=>void}) {
  const input=useRef<HTMLInputElement>(null);
  const [busy,setBusy]=useState(false),[notice,setNotice]=useState("");
  const [remaining,setRemaining]=useState(state.retryAfterMs);
  const mounted=useRef(true);
  useLayoutEffect(()=>{mounted.current=true;const field=input.current;return()=>{mounted.current=false;if(field)field.value="";};},[]);
  useEffect(()=>{setRemaining(state.retryAfterMs);const timer=setInterval(()=>setRemaining(value=>Math.max(0,value-1000)),1000);return()=>clearInterval(timer);},[state.retryAfterMs]);
  return <main className="app-lock-screen"><form className="app-lock-card" onSubmit={event=>{
    event.preventDefault();if(busy||remaining>0)return;
    const params={passcode:input.current?.value??""};if(input.current)input.current.value="";
    setBusy(true);setNotice("");
    void client.unlockApp!(params).then(value=>{if(mounted.current){if(value.locked)setNotice("Passcode was not accepted.");update(value);}})
      .catch(()=>{if(mounted.current)setNotice("Could not unlock. Try again.");})
      .finally(()=>{params.passcode="";if(mounted.current)setBusy(false);});
  }}><h1>Contact Hub is locked</h1><p>Synchronization continues.</p>
    <label>Passcode<input ref={input} type="password" autoFocus autoComplete="off" minLength={4} maxLength={256} required disabled={busy||remaining>0}/></label>
    <p role="status">{remaining>0?`Try again in ${Math.ceil(remaining/1000)} seconds.`:notice}</p>
    <button disabled={busy||remaining>0} type="submit">Unlock</button>
  </form></main>;
}
export function AppLockButton({ inPreferences = false }: { inPreferences?: boolean } = {}) {
  const context=useContext(Context);const [open,setOpen]=useState(false);
  const { t } = useLocale();
  if(!context)return null;
  return <><button type="button" className={inPreferences ? "preferences-palette-accent" : "app-settings-button"}
    aria-label={t("Passcode")} title={t("Passcode")} data-setting={inPreferences ? "app-passcode" : undefined} aria-haspopup="dialog" onClick={()=>setOpen(true)}>{inPreferences ? t("Passcode") : <LockKeyhole size={18} aria-hidden="true" />}</button>
    {open&&<LockSettings context={context} close={()=>setOpen(false)}/>}</>;
}
function LockSettings({context,close}:{context:LockContext;close:()=>void}) {
  const {client,state,lock,update}=context;
  const { t } = useLocale();
  const existing=useRef<HTMLInputElement>(null),next=useRef<HTMLInputElement>(null),confirm=useRef<HTMLInputElement>(null);
  const [idle,setIdle]=useState(state.idleSeconds),[busy,setBusy]=useState(false),[notice,setNotice]=useState("");
  const [changePasscode,setChangePasscode]=useState(!state.configured);
  const mounted=useRef(true);
  const clear=()=>{for(const ref of [existing,next,confirm])if(ref.current)ref.current.value="";};
  useLayoutEffect(()=>{mounted.current=true;const field=existing.current;const previous=document.activeElement;existing.current?.focus();if(!state.configured)next.current?.focus();return()=>{mounted.current=false;if(field)field.value="";if(previous instanceof HTMLElement&&previous.isConnected)previous.focus();};},[]);
  useLayoutEffect(()=>{const fields=[next.current,confirm.current];return()=>{for(const field of fields)if(field)field.value="";};},[changePasscode]);
  const save=(remove:boolean)=>{
    if(busy)return;
    if(!remove&&changePasscode&&next.current?.value!==confirm.current?.value){clear();setNotice("Passcodes do not match.");return;}
    const params={existingPasscode:state.configured?existing.current?.value??"":null,passcode:remove?null:changePasscode?next.current?.value??"":existing.current?.value??"",idleSeconds:idle};
    clear();setBusy(true);setNotice("");
    void client.configureAppLock!(params).then(value=>{if(mounted.current){update(value);close();}})
      .catch(()=>{if(mounted.current)setNotice("Could not save. Verify the existing passcode and try again after the retry delay.");})
      .finally(()=>{params.passcode=null;params.existingPasscode=null;if(mounted.current)setBusy(false);});
  };
  return <div className="app-lock-backdrop"><form className="app-lock-card" role="dialog" aria-modal="true" aria-labelledby="passcode-heading" onKeyDown={event=>{
    if(event.key==="Escape"){event.preventDefault();event.stopPropagation();if(!busy){clear();close();}}
    if(event.key==="Tab") {
      const items=Array.from(event.currentTarget.querySelectorAll<HTMLElement>("input:not(:disabled),select:not(:disabled),button:not(:disabled)"));
      const first=items[0],last=items.at(-1);
      if(event.shiftKey&&document.activeElement===first){event.preventDefault();last?.focus();}
      else if(!event.shiftKey&&document.activeElement===last){event.preventDefault();first?.focus();}
    }
  }} onSubmit={event=>{event.preventDefault();save(false);}}>
    <h2 id="passcode-heading">Application passcode</h2><p>Lock at startup, with Ctrl+L, or after inactivity. Synchronization continues.</p>
    {state.configured&&<label>Existing passcode<input ref={existing} type="password" autoComplete="off" required minLength={4} maxLength={256} disabled={busy}/></label>}
    {state.configured&&<label className="app-lock-change"><input type="checkbox" checked={changePasscode} disabled={busy} onChange={event=>{setChangePasscode(event.target.checked);if(next.current)next.current.value="";if(confirm.current)confirm.current.value="";}}/>Change passcode</label>}
    {changePasscode&&<><label>{state.configured?"New passcode":"Passcode"}<input ref={next} type="password" autoComplete="off" required minLength={4} maxLength={256} disabled={busy}/></label>
    <label>Confirm passcode<input ref={confirm} type="password" autoComplete="off" required minLength={4} maxLength={256} disabled={busy}/></label></>}
    <label>Lock after inactivity<select value={idle} onChange={event=>setIdle(Number(event.target.value))} disabled={busy}>{idleDelays.map((seconds,index)=><option key={seconds} value={seconds}>{seconds===0 ? t("Only when I lock it") : ["1 minute","5 minutes","15 minutes","1 hour","5 hours"][index-1]}</option>)}</select></label>
    <p role="status">{notice}</p><div className="app-lock-actions"><button type="button" disabled={busy} onClick={()=>{clear();close();}}>Cancel</button>
      {state.configured&&<><button type="button" disabled={busy} onClick={()=>save(true)}>Remove passcode</button><button type="button" disabled={busy} onClick={lock}>Lock now</button></>}
      <button type="submit" disabled={busy}>Save</button></div>
  </form></div>;
}
