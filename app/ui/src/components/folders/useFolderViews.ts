import { useEffect,useLayoutEffect,useMemo,useRef,useState } from "react";
import type { AccountSummary,CoreClient,PluginSummary } from "../../core";
import { folderRefreshCapability,folderSession,watchFolders } from "./folderReads";
export function useFolderViews(client:CoreClient,accountId:string,account:AccountSummary|null|undefined,plugin:PluginSummary|null|undefined){
  const session=useMemo(()=>folderSession(client,accountId),[client,accountId]),[,render]=useState(0);
  const enabled=typeof client.listChatFolders==="function",canRefresh=enabled&&typeof client.refreshChatFolders==="function"&&account?.enabled===true&&account.phase==="running"
    &&account.state==="connected"&&!account.reconnecting&&plugin?.phase==="running"&&folderRefreshCapability(plugin);
  const allowed=useRef(canRefresh),watch=useRef<{session:typeof session;controller:ReturnType<typeof watchFolders>}|null>(null);
  useLayoutEffect(()=>{const previous=allowed.current;allowed.current=canRefresh;if(previous&&!canRefresh)session.invalidate();},[canRefresh,session]);
  useEffect(()=>{if(!enabled)return;const next=watchFolders(client,accountId,session,()=>render(value=>value+1),()=>allowed.current);watch.current={session,controller:next};
    return()=>{next.dispose();if(watch.current?.controller===next)watch.current=null;};},[client,accountId,session,enabled]);
  const controller=watch.current?.session===session?watch.current.controller:null;
  return {session,state:session.snapshot(),watching:controller?.snapshot(),enabled,canRefresh,
    reloadCached:()=>session.reloadCached(),refresh:()=>controller?.refresh()};
}
