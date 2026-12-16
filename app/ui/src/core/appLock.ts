import type { AppLockState,CoreClient,CoreOperations } from "./index";
export const idleDelays=[0,60,300,900,3600,18000] as const;
export const lockMethods=new Set<keyof CoreOperations>(["getAppLock","lockApp","unlockApp","configureAppLock","appLockActivity"]);
const object=(value:unknown):value is Record<string,unknown>=>!!value&&typeof value==="object"&&!Array.isArray(value);
const passcode=(value:unknown)=>typeof value==="string"&&new TextEncoder().encode(value).length>=4&&new TextEncoder().encode(value).length<=256;
export function validLockState(value:unknown):value is AppLockState {
  return object(value)&&Object.keys(value).length===4&&typeof value.configured==="boolean"&&typeof value.locked==="boolean"
    &&(value.configured||!value.locked)&&idleDelays.includes(value.idleSeconds as typeof idleDelays[number])
    &&typeof value.retryAfterMs==="number"&&Number.isSafeInteger(value.retryAfterMs)&&value.retryAfterMs>=0;
}
export function validLockParams(method:keyof CoreOperations,value:unknown):boolean {
  if(!object(value))return false;
  const keys=Object.keys(value).sort().join(",");
  if(method==="unlockApp")return keys==="passcode"&&passcode(value.passcode);
  if(method==="configureAppLock")return keys==="existingPasscode,idleSeconds,passcode"&&(value.passcode===null||passcode(value.passcode))
    &&(value.existingPasscode===null||passcode(value.existingPasscode))&&idleDelays.includes(value.idleSeconds as typeof idleDelays[number]);
  return lockMethods.has(method)&&keys==="";
}
export function lockSupport(client:CoreClient):"absent"|"complete"|"incomplete" {
  const count=[client.getAppLock,client.lockApp,client.unlockApp,client.configureAppLock,client.appLockActivity].filter(value=>typeof value==="function").length;
  return count===0?"absent":count===5?"complete":"incomplete";
}
