import { OwnProfileEditorSection,type OwnProfileEditorHandle } from "./OwnProfileEditorSection";
import { ownProfileSupported,ownProfileUser } from "../../core/ownProfile";
import { ProfilePhotoSection,type ProfilePhotoHandle } from "./ProfilePhotoSection";
import { useLocale } from "../../i18n";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, PluginSummary, ProfileSummary } from "../../core";
import { profileRead, watchProfile, type ProfileTarget } from "./profileRead";
import { UserProfileActions } from "./UserProfileActions";
import { ContactActions } from "./ContactActions";
import { ProfileStories } from "./ProfileStories";
import { BotCommandsBox } from "../thread/BotCommandsBox";
import { userWork } from "./userControls";
import { PersonCategoryEditor } from "../relationships/PersonCategoryEditor";
import { LocalActivitySection, useContactActivityStatus, type ActivityModel } from "./LocalActivity";
import "./profile.css";

export function profileAvailable(account: AccountSummary | null | undefined, plugin: PluginSummary | null | undefined, capability: "profile" | "contacts.info" | "blocked" | "lookup.username" | "lookup.phone") {
  return account?.enabled === true && account.phase === "running" && account.state === "connected"
    && !account.reconnecting && plugin?.phase === "running" && plugin.capabilities?.[capability] === true;
}
const statuses: Record<string, string> = {
  online: "Online", offline: "Offline", recently: "Recently", within_week: "Within a week",
  within_month: "Within a month", long_ago: "A long time ago", hidden: "Hidden",
};
function observedTime(value: string | null | undefined, format: (date: Date) => string, unknown: string) {
  if (value === null || value === undefined) return null;
  const number = Number(value), time = new Date(number);
  return Number.isSafeInteger(number) && !Number.isNaN(time.getTime()) ? format(time) : unknown;
}
function Observations({ profile: p, activity }: { profile: ProfileSummary; activity?: ActivityModel }) {
  const { t, renderNotice, formatDate, formatNumber } = useLocale();
  const activityStatus = useContactActivityStatus(activity?.view ?? null, p.status);
  const fields: [string, string | boolean | null][] = [
    ["First name", p.firstName], ["Last name", p.lastName], ["Username", p.username], ["Phone", p.phone],
    ["Bio", p.bio], ["Birthday", p.birthday], ["Blocked", p.isBlocked], ["Contact", p.isContact],
    ["Premium", p.isPremium], ["Common chats", p.commonChatsCount === null ? null : formatNumber(BigInt(p.commonChatsCount))],
    ["Status", activityStatus ?? (p.status ? (Object.hasOwn(statuses, p.status.state) ? renderNotice(statuses[p.status.state]) : t("Unknown status")) : null)],
    ["Last seen", activityStatus ? null : observedTime(p.status?.lastSeenAt, date => formatDate(date, { dateStyle: "medium", timeStyle: "short" }), t("Time unavailable"))], ["Online until", observedTime(p.status?.until, date => formatDate(date, { dateStyle: "medium", timeStyle: "short" }), t("Time unavailable"))],
  ];
  return <><h3 dir="auto">{p.displayName || t("Name unavailable")}</h3>
    <dl className="profile-fields">{fields.filter(([, value]) => value !== null).map(([label, value]) =>
      <div key={label}><dt>{renderNotice(label)}</dt><dd dir="auto">{typeof value === "boolean" ? value ? t("Yes") : t("No") : value}</dd></div>)}</dl></>;
}

export function ProfileCard({ client, target, account, plugin, available, close, localActivity }: {
  client: CoreClient; target: ProfileTarget; account?: AccountSummary | null; plugin?: PluginSummary | null;
  available: boolean; close: () => void; localActivity?: ActivityModel;
}) {
  const { t, renderNotice } = useLocale();
  const targetKey = JSON.stringify(target);
  const session = useMemo(() => profileRead(client, target), [client, targetKey]);
  const dialog = useRef<HTMLDialogElement>(null),photo=useRef<ProfilePhotoHandle>(null),editor=useRef<OwnProfileEditorHandle>(null),ownSubject=useMemo<{userId:string|null}>(()=>({userId:null}),[client,targetKey]);
  const watch = useRef<{ session: typeof session; controller: ReturnType<typeof watchProfile> } | null>(null);
  const availableRef = useRef(available);
  const [, render] = useState(0), heading = useId();
  const state = session.snapshot();
  const activity = target.kind === "sender" && target.thread.topicId === null
    && localActivity?.view?.thread.accountId === target.thread.accountId
    && localActivity.view.thread.chatId === target.thread.chatId
    && localActivity.view.userId === state.value?.profile.userId ? localActivity : undefined;
  if(target.kind==="own"&&state.value&&ownProfileUser(state.value.profile.userId))ownSubject.userId=state.value.profile.userId;
  const currentWatch = watch.current?.session === session ? watch.current.controller : null;
  const watching = currentWatch?.snapshot();
  const invalidate = () => { session.invalidate(); render(value => value + 1); };
  useLayoutEffect(() => { availableRef.current = available; if (!available) invalidate(); }, [available, session]);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  useEffect(() => {
    const controller = watchProfile(client, target, session, () => render(value => value + 1), () => availableRef.current,()=>photo.current?.invalidate());
    watch.current = { session, controller };
    return () => { controller.dispose(); if (watch.current?.controller === controller) watch.current = null; };
  }, [session]);
  return <dialog ref={dialog} className="account-dialog profile-card" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); if(!photo.current?.close()&&!editor.current?.close())close(); }}>
    <header><h2 id={heading}>{target.kind === "own" ? t("My profile") : t("User profile")}</h2></header>
    <div className="account-dialog-body">
      <p className="profile-context" dir="auto">{account?.label || t("Selected account")} · {plugin?.name || t("Messenger")}</p>
      {!watching?.watching && !watching?.failed && <p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed && <p role="status">{t("Could not watch account changes. Close and reopen the profile.")}</p>}
      {state.busy && <p role="status">{t("Loading profile…")}</p>}
      {!state.value&&userWork(client).writing(account?.accountId??"")&&<p role="status">{t(userWork(client).contactWriting(account?.accountId??"")?"A user action is still pending for this account.":"A blocking action is still pending for this account.")}</p>}
      {state.notice && !watching?.failed && <p role="status">{renderNotice(state.notice)}</p>}
      {state.value && available && watching?.watching && <><Observations profile={state.value.profile} activity={activity}/>
        {activity && <LocalActivitySection model={activity}/>}
        {target.kind === "sender" && <PersonCategoryEditor client={client}
          target={{ accountId: state.value.accountId, userId: state.value.profile.userId }}/>}
        <ProfilePhotoSection ref={photo} client={client} accountId={state.value.accountId} userId={state.value.profile.userId} accountLabel={account?.label||t("Selected account")} userLabel={state.value.profile.displayName||t("Name unavailable")} context={state.value.photoContext}
          fresh={!state.proofStale&&!state.busy&&plugin?.capabilities?.["profile.photos"]===true} current={currentWatch?.current()??(()=>false)}/>
        {target.kind==="sender"&&currentWatch&&<UserProfileActions client={client} view={state.value} plugin={plugin} fresh={!state.proofStale&&!state.busy}
          proofCurrent={currentWatch.current()} originCurrent={currentWatch.origin()}/>}
        {target.kind==="sender"&&currentWatch&&!state.proofStale&&!state.busy&&state.value.userContext
          &&plugin?.capabilities?.stories===true&&typeof client.listProfileStories==="function"&&
          <ProfileStories key={state.value.userContext} client={client} accountId={state.value.accountId}
            userId={state.value.profile.userId} context={state.value.userContext} current={currentWatch.current()}/>}
        {target.kind==="sender"&&currentWatch&&plugin?.capabilities?.["contacts.edit"]===true&&<ContactActions client={client} accountId={state.value.accountId}
          user={state.value.profile} context={state.value.contactContext} fresh={!state.proofStale&&!state.busy}
          proofCurrent={currentWatch.current()} originCurrent={currentWatch.origin()}/>}
        {target.kind==="sender"&&plugin?.capabilities?.["bots.commands"]===true&&<BotCommandsBox client={client}
          source={{kind:"sender",thread:target.thread,selection:target.selection,scope:"private"}} available={available} fresh={!state.proofStale&&!state.busy}/>}</>}
      {target.kind==="own"&&ownSubject.userId&&(ownProfileSupported(plugin)||userWork(client).ownProfileEditorKnown(target.accountId,ownSubject.userId))&&typeof client.readOwnProfileEdit==="function"&&typeof client.reviewOwnProfileUpdate==="function"&&typeof client.updateOwnProfile==="function"&&typeof client.ownProfileUpdateStatus==="function"&&typeof client.discardOwnProfileUpdate==="function"&&<OwnProfileEditorSection ref={editor} client={client} accountId={target.accountId} userId={ownSubject.userId}
        available={available&&!!watching?.watching&&!!ownProfileSupported(plugin)} fresh={!!ownProfileSupported(plugin)&&!!state.value&&!state.proofStale&&!state.busy} current={currentWatch?.origin()??(()=>false)}/>}
    </div>
    <footer><button type="button" onClick={close}>{t("Close profile")}</button>
      <button type="button" disabled={!available || !watching?.watching || state.busy||userWork(client).writing(account?.accountId??"")} onClick={() => void currentWatch?.read()}>{t("Refresh profile")}</button></footer>
  </dialog>;
}
