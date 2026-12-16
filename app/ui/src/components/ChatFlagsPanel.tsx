import { LocalFolderMembership } from "./folders/LocalFolderMembership";
import type { LocalFolder } from "../core/localFolders";
import { ChatNotificationEditor } from "./notifications/ChatNotificationEditor";
import { ChatWallpaperEditor } from "./ChatWallpaper";
import { ChatExportButton } from "./ChatExportButton";
import { chatNoticeRead } from "./chatNoticeRead";
import { ChatLeavePanel } from "./ChatLeavePanel";
import { chatLeaveAccess,hasChatLeaveAttempts } from "./chatLeave";
import { ClearHistoryPanel } from "./ClearHistoryPanel";
import { clearHistoryAccess } from "./clearHistory";
import { GroupPhotoPanel } from "./groups/GroupPhotoPanel";
import { groupPhotoAccess } from "./groups/groupPhoto";
import { GroupPermissionsPanel } from "./groups/GroupPermissionsPanel";
import { groupPermissionsAccess } from "./groups/groupPermissions";
import { GroupInviteLinkPanel } from "./groups/GroupInviteLinkPanel";
import { groupInviteLinkAccess } from "./groups/groupInviteLink";
import { useLocale } from "../i18n";
import { useId, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import type { AccountSummary, ChatSummary, CoreClient, PluginSummary } from "../core";
import { GroupSlowModePanel } from "./groups/GroupSlowModePanel";
import { groupSlowModeAccess } from "./groups/groupSlowMode";
import { GroupMetadataPanel } from "./groups/GroupMetadataPanel";
import { groupMetadataAccess } from "./groups/groupMetadata";
import { chatFlags, durationSeconds, finiteMuteUntil, flagPermissions, flagSession } from "./chatFlags";
import { PersonCategoryEditor } from "./relationships/PersonCategoryEditor";

type Review = { kind: "mute"; until: string } | { kind: "unmute" } | { kind: "ttl"; seconds: number };
export function ChatFlagsPanel({ client, row, account, plugin, close, localFolders, exportAvailable = false, wallpaperFileAvailable = false }: {
  client: CoreClient; row: ChatSummary; account: AccountSummary; plugin: PluginSummary; close: () => void; exportAvailable?: boolean; wallpaperFileAvailable?: boolean; localFolders?: LocalFolder[];
}) {
  const { t, renderNotice, formatDate, formatNumber } = useLocale();
  const { accountId, chatId, topicId } = row.thread;
  const fieldId = useId();
  const [leaveOpen,setLeaveOpen]=useState(false),leaveOpener=useRef<HTMLButtonElement|null>(null);
  const [clearOpen,setClearOpen]=useState(false),clearOpener=useRef<HTMLButtonElement|null>(null);
  const [photoOpen,setPhotoOpen]=useState(false),photoOpener=useRef<HTMLButtonElement|null>(null);
  const [permissionsOpen,setPermissionsOpen]=useState(false),permissionsOpener=useRef<HTMLButtonElement|null>(null);
  const [inviteOpen,setInviteOpen]=useState(false),inviteOpener=useRef<HTMLButtonElement|null>(null);
  const [slowModeOpen,setSlowModeOpen]=useState(false),slowModeOpener=useRef<HTMLButtonElement|null>(null);
  const [metadataOpen,setMetadataOpen]=useState(false),metadataOpener=useRef<HTMLButtonElement|null>(null);
  const allowed = flagPermissions(plugin, account, row.thread);
  const permissions = useRef(allowed);
  permissions.current = allowed;
  const session = useMemo(() => flagSession(client, plugin.pluginId, { accountId, chatId, topicId }, () => permissions.current),
    [client, plugin.pluginId, accountId, chatId, topicId]);
  const [, render] = useReducer(n => n + 1, 0);
  const [muteMode, setMuteMode] = useState("duration");
  const [muteDuration, setMuteDuration] = useState("");
  const [muteUnit, setMuteUnit] = useState(60);
  const [muteEnd, setMuteEnd] = useState("");
  const [ttl, setTtl] = useState("");
  const [ttlUnit, setTtlUnit] = useState(1);
  const [review, setReview] = useState<Review | null>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const reviewOpener = useRef<HTMLButtonElement | null>(null);
  const restoreReviewFocus = useRef(false);
  useLayoutEffect(() => { closeButton.current?.focus(); }, []);
  useLayoutEffect(() => session.subscribe(render), [session]);
  useLayoutEffect(()=>{let active=true,stop:(()=>void)|undefined;const noticeRead=chatNoticeRead(row.thread,()=>session.state().reading,listener=>session.subscribe(listener));void client.subscribe(change=>{if(active&&noticeRead.consume(change))return;if(active&&change.kind==="chatInvalidated"&&change.accountId===accountId&&change.chatId===chatId){session.invalidate();setReview(null);render();}}).then(value=>{if(active)stop=value;else value();},()=>{if(active){session.invalidate();setReview(null);render();}});return()=>{active=false;stop?.();noticeRead.dispose();};},[client,session,accountId,chatId]);
  useLayoutEffect(() => { session.invalidate(); setReview(null); render(); return () => session.invalidate(); },
    [session, allowed.refresh, allowed.pinned, allowed.markedUnread, allowed.archived, allowed.muted, allowed.autoDeleteSeconds]);
  useLayoutEffect(() => { if (review) confirmButton.current?.focus(); else if (restoreReviewFocus.current) {
    restoreReviewFocus.current = false; reviewOpener.current?.focus();
  } }, [review]);
  const run = (work: Promise<void>) => { render(); void work.finally(render); };
  const { context, busy, message, capacityBlocked } = session.state();
  const disabled = busy || !context?.contextToken || capacityBlocked;
  const canMute = !disabled && allowed.muted && context?.canSetMute === true && !session.attempt("muted");
  const canTtl = !disabled && allowed.autoDeleteSeconds && context?.canSetAutoDelete === true && context.autoDeleteSeconds !== null && !session.attempt("autoDeleteSeconds");
  const proposedSeconds = durationSeconds(muteDuration, muteUnit);
  const endNumber = muteMode === "duration" ? proposedSeconds === null ? NaN : Math.floor(Date.now() / 1000) * 1000 + proposedSeconds * 1000 : Date.parse(muteEnd);
  const proposedEnd = String(endNumber);
  const proposedTtl = durationSeconds(ttl, ttlUnit);
  const startReview = (value: Review, opener: HTMLButtonElement) => { reviewOpener.current = opener; setReview(value); };
  const cancelReview = () => { restoreReviewFocus.current = true; setReview(null); };
  const status = (field: "muted" | "autoDeleteSeconds", value: string) => session.attempt(field) === "pending" ? t("Pending") :
    session.attempt(field) === "unknown" ? t("Outcome unknown") : value;
  const unitOptions = <><option value={1}>{t("Seconds")}</option><option value={60}>{t("Minutes")}</option>
    <option value={3600}>{t("Hours")}</option><option value={86400}>{t("Days")}</option></>;
  return <><section className="chat-flags-panel" role="dialog" aria-label={t("Chat preferences for {title}", { title: row.title || t("Chat") })}
    onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); if (review) cancelReview(); else close(); } }}>
    <button type="button" ref={closeButton} onClick={close}>{t("Close")}</button>
    <strong>{row.title || t("Chat")}</strong>
    <p>{t("Whole-chat preferences, including all topics.")}</p>
    {topicId === null && <ChatNotificationEditor client={client} thread={{ accountId, chatId, topicId }}/>}
    {topicId === null && !!localFolders?.length && client.getLocalFolderMembership && client.setLocalFolderMembership &&
      <LocalFolderMembership client={client} thread={row.thread} folders={localFolders}/>}
    {topicId === null && <ChatWallpaperEditor client={client} thread={{ accountId, chatId, topicId }} chooseFile={wallpaperFileAvailable}/>}
    <ChatExportButton client={client} row={row} available={exportAvailable}/>
    {topicId === null && (row.kind === "dm" || row.kind === "secret") && <PersonCategoryEditor client={client} target={{ accountId, chatId }}/>}
    {groupMetadataAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{metadataOpener.current=event.currentTarget;setMetadataOpen(true);}}>{t("Group title and description")}</button>}
    {groupInviteLinkAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{inviteOpener.current=event.currentTarget;setInviteOpen(true);}}>{t("Group invite link")}</button>}
    {groupPhotoAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{photoOpener.current=event.currentTarget;setPhotoOpen(true);}}>{t("Group photo")}</button>}
    {groupPermissionsAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{permissionsOpener.current=event.currentTarget;setPermissionsOpen(true);}}>{t("Group permissions")}</button>}
    {groupSlowModeAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{slowModeOpener.current=event.currentTarget;setSlowModeOpen(true);}}>{t("Group slow mode")}</button>}
    {(chatLeaveAccess(client,account,plugin,row).read||hasChatLeaveAttempts(client,row.thread))&&<button type="button" aria-haspopup="dialog" onClick={event=>{leaveOpener.current=event.currentTarget;setLeaveOpen(true);}}>{t("Leave group or channel")}</button>}
    {clearHistoryAccess(client,account,plugin,row).read&&<button type="button" aria-haspopup="dialog" onClick={event=>{clearOpener.current=event.currentTarget;setClearOpen(true);}}>{t("Clear chat history")}</button>}
    <button type="button" disabled={!allowed.refresh || busy} onClick={() => { setReview(null); run(session.refresh()); }}>{t("Refresh flags")}</button>
    {chatFlags.map(flag => {
      const observed = context?.[flag];
      const attempt = session.attempt(flag);
      const name = flag === "pinned" ? "Pinned" : flag === "markedUnread" ? "Manual unread" : "Archived";
      return <div key={flag}><span>{renderNotice(name)} · {attempt === "unknown" ? t("Outcome unknown") : attempt === "pending" ? t("Pending") :
        observed == null ? t("Unknown") : observed ? t("Yes") : t("No")}</span>
        {typeof observed === "boolean" && <button type="button" disabled={!allowed[flag] || disabled || !!attempt || !!review}
          onClick={() => run(session.set(flag, !observed))}>{flag === "pinned" ? observed ? t("Unpin chat") : t("Pin chat") :
            flag === "markedUnread" ? observed ? t("Clear unread mark") : t("Mark as unread") :
            observed ? t("Move to inbox") : t("Archive chat")}</button>}</div>;
    })}
    <fieldset disabled={!canMute || !!review}>
      <legend>{t("Notifications for the whole chat")}</legend>
      <p>{status("muted", context?.muteState === "inherited" ? t("Inherited setting; effective mute is unknown.") :
        context?.muteState === "explicit" && context.muteUntil !== null ? context.muted ?
          t("Muted until {time}", { time: formatDate(Number(context.muteUntil), { dateStyle: "short", timeStyle: "short" }) }) : t("Explicitly unmuted") :
          context?.muteState === "explicit" && context.muted ? t("Muted") : t("Unknown"))}</p>
      <p>{t("Choose a positive whole duration or a future local end time. Mute is finite.")}</p>
      <div className="chat-setting-field"><label htmlFor={`${fieldId}-mute-mode`}>{t("Mute using")}</label>
        <select id={`${fieldId}-mute-mode`} value={muteMode} onChange={e => setMuteMode(e.target.value)}>
          <option value="duration">{t("Duration")}</option><option value="end">{t("Local end date and time")}</option></select></div>
      {muteMode === "duration" ? <div className="chat-setting-inputs">
        <div className="chat-setting-field"><label htmlFor={`${fieldId}-mute-duration`}>{t("Mute duration")}</label>
          <input id={`${fieldId}-mute-duration`} type="text" inputMode="numeric" maxLength={10} value={muteDuration} onChange={e => setMuteDuration(e.target.value)} /></div>
        <div className="chat-setting-field"><label htmlFor={`${fieldId}-mute-unit`}>{t("Mute duration unit")}</label>
          <select id={`${fieldId}-mute-unit`} value={muteUnit} onChange={e => setMuteUnit(Number(e.target.value))}>{unitOptions}</select></div>
      </div> : <div className="chat-setting-field"><label htmlFor={`${fieldId}-mute-end`}>{t("Local end date and time")}</label>
        <input id={`${fieldId}-mute-end`} type="datetime-local" value={muteEnd} onChange={e => setMuteEnd(e.target.value)} /></div>}
      <div><button type="button" disabled={!finiteMuteUntil(proposedEnd)} onClick={e => startReview({ kind: "mute", until: proposedEnd }, e.currentTarget)}>{t("Review timed mute")}</button>
        <button type="button" onClick={e => startReview({ kind: "unmute" }, e.currentTarget)}>{t("Review explicit unmute")}</button></div>
    </fieldset>
    {(!context?.canSetMute || !allowed.muted) && <p>{t("Mute is read-only until a supported fresh notification snapshot is available.")}</p>}
    <fieldset disabled={!canTtl || !!review}>
      <legend>{t("Auto-delete for the whole chat")}</legend>
      <p>{status("autoDeleteSeconds", context?.autoDeleteSeconds == null ? t("Unknown") : context.autoDeleteSeconds === 0 ? t("Off") :
        t("Current timer: {seconds} seconds", { seconds: formatNumber(context.autoDeleteSeconds) }))}</p>
      <div className="chat-setting-inputs"><div className="chat-setting-field"><label htmlFor={`${fieldId}-ttl-duration`}>{t("Custom auto-delete duration")}</label>
          <input id={`${fieldId}-ttl-duration`} type="text" inputMode="numeric" maxLength={10} value={ttl} onChange={e => setTtl(e.target.value)} /></div>
        <div className="chat-setting-field"><label htmlFor={`${fieldId}-ttl-unit`}>{t("Auto-delete duration unit")}</label>
          <select id={`${fieldId}-ttl-unit`} value={ttlUnit} onChange={e => setTtlUnit(Number(e.target.value))}>{unitOptions}</select></div></div>
      <p>{t("Custom durations are subject to messenger validation (maximum 2147483647 seconds).")}</p>
      <div><button type="button" disabled={proposedTtl === null} onClick={e => proposedTtl !== null && startReview({ kind: "ttl", seconds: proposedTtl }, e.currentTarget)}>{t("Review auto-delete timer")}</button>
        <button type="button" onClick={e => startReview({ kind: "ttl", seconds: 0 }, e.currentTarget)}>{t("Review auto-delete off")}</button></div>
    </fieldset>
    {(!context?.canSetAutoDelete || !allowed.autoDeleteSeconds) && <p>{t("Auto-delete is read-only. This version supports known creators and admins allowed to change chat info in joined groups and channels.")}</p>}
    {review && <div className="chat-setting-review" role="group" aria-label={t("Confirm chat preference")}>
      <p>{review.kind === "mute" ? t("Confirm explicit mute until {time}?", { time: formatDate(Number(review.until), { dateStyle: "short", timeStyle: "short" }) }) :
        review.kind === "unmute" ? t("Confirm explicit unmute for the whole chat?") : review.seconds === 0 ? t("Confirm auto-delete off for the whole chat?") :
          t("Confirm auto-delete after {seconds} seconds?", { seconds: formatNumber(review.seconds) })}</p>
      <button type="button" ref={confirmButton} disabled={review.kind === "ttl" ? !canTtl : !canMute || review.kind === "mute" && !finiteMuteUntil(review.until)} onClick={() => {
        const action = review; setReview(null); closeButton.current?.focus(); run(action.kind === "ttl" ? session.setAutoDelete(action.seconds) : session.setMuted(action.kind === "mute", action.kind === "mute" ? action.until : undefined));
      }}>{t("Confirm chat preference")}</button>
      <button type="button" onClick={cancelReview}>{t("Cancel")}</button>
    </div>}
    {(message || capacityBlocked) && <p role="status">{message ? renderNotice(message) : t("Refresh unresolved flags before changing another chat.")}</p>}
  </section>{leaveOpen&&<ChatLeavePanel client={client} row={row} account={account} plugin={plugin} close={()=>{setLeaveOpen(false);leaveOpener.current?.focus();}}/>}{clearOpen&&<ClearHistoryPanel client={client} row={row} account={account} plugin={plugin} close={()=>{setClearOpen(false);clearOpener.current?.focus();}}/>}{photoOpen&&<GroupPhotoPanel client={client} row={row} account={account} plugin={plugin} close={()=>{setPhotoOpen(false);photoOpener.current?.focus();}}/>}{permissionsOpen&&<GroupPermissionsPanel client={client} row={row} account={account} plugin={plugin} close={()=>{setPermissionsOpen(false);permissionsOpener.current?.focus();}}/>}{inviteOpen&&<GroupInviteLinkPanel client={client} row={row} account={account} plugin={plugin} close={()=>{setInviteOpen(false);inviteOpener.current?.focus();}}/>}{slowModeOpen&&<GroupSlowModePanel client={client} row={row} account={account} plugin={plugin} close={()=>{setSlowModeOpen(false);slowModeOpener.current?.focus();}}/>}{metadataOpen&&<GroupMetadataPanel client={client} row={row} account={account} plugin={plugin} close={()=>{setMetadataOpen(false);metadataOpener.current?.focus();}}/>}</>;
}
