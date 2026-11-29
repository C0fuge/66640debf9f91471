import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, PluginSummary, ProfileSummary } from "../../core";
import { profileRead, watchProfile, type ProfileTarget } from "./profileRead";
import "./profile.css";

export function profileAvailable(account: AccountSummary | null | undefined, plugin: PluginSummary | null | undefined, capability: "profile" | "contacts.info") {
  return account?.enabled === true && account.phase === "running" && account.state === "connected"
    && !account.reconnecting && plugin?.phase === "running" && plugin.capabilities?.[capability] === true;
}
const statuses: Record<string, string> = {
  online: "Online", offline: "Offline", recently: "Recently", within_week: "Within a week",
  within_month: "Within a month", long_ago: "A long time ago", hidden: "Hidden",
};
function observedTime(value: string | null | undefined) {
  if (value === null || value === undefined) return null;
  const number = Number(value), time = new Date(number);
  return Number.isSafeInteger(number) && !Number.isNaN(time.getTime()) ? time.toLocaleString() : "Time unavailable";
}
function Observations({ profile: p }: { profile: ProfileSummary }) {
  const fields: [string, string | boolean | null][] = [
    ["First name", p.firstName], ["Last name", p.lastName], ["Username", p.username], ["Phone", p.phone],
    ["Bio", p.bio], ["Birthday", p.birthday], ["Blocked", p.isBlocked], ["Contact", p.isContact],
    ["Premium", p.isPremium], ["Common chats", p.commonChatsCount],
    ["Status", p.status ? (Object.hasOwn(statuses, p.status.state) ? statuses[p.status.state] : "Unknown status") : null],
    ["Last seen", observedTime(p.status?.lastSeenAt)], ["Online until", observedTime(p.status?.until)],
  ];
  return <><h3 dir="auto">{p.displayName || "Name unavailable"}</h3>
    <dl className="profile-fields">{fields.filter(([, value]) => value !== null).map(([label, value]) =>
      <div key={label}><dt>{label}</dt><dd dir="auto">{typeof value === "boolean" ? value ? "Yes" : "No" : value}</dd></div>)}</dl></>;
}

export function ProfileCard({ client, target, account, plugin, available, close }: {
  client: CoreClient; target: ProfileTarget; account?: AccountSummary | null; plugin?: PluginSummary | null;
  available: boolean; close: () => void;
}) {
  const targetKey = JSON.stringify(target);
  const session = useMemo(() => profileRead(client, target), [client, targetKey]);
  const dialog = useRef<HTMLDialogElement>(null);
  const watch = useRef<{ session: typeof session; controller: ReturnType<typeof watchProfile> } | null>(null);
  const availableRef = useRef(available);
  const [, render] = useState(0), heading = useId();
  const state = session.snapshot();
  const currentWatch = watch.current?.session === session ? watch.current.controller : null;
  const watching = currentWatch?.snapshot();
  const invalidate = () => { session.invalidate(); render(value => value + 1); };
  useLayoutEffect(() => { availableRef.current = available; if (!available) invalidate(); }, [available, session]);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  useEffect(() => {
    const controller = watchProfile(client, target, session, () => render(value => value + 1), () => availableRef.current);
    watch.current = { session, controller };
    return () => { controller.dispose(); if (watch.current?.controller === controller) watch.current = null; };
  }, [session]);
  return <dialog ref={dialog} className="account-dialog profile-card" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <header><h2 id={heading}>{target.kind === "own" ? "My profile" : "User profile"}</h2></header>
    <div className="account-dialog-body">
      <p className="profile-context" dir="auto">{account?.label || "Selected account"} · {plugin?.name || "Messenger"}</p>
      {!watching?.watching && !watching?.failed && <p role="status">Watching account changes…</p>}
      {watching?.failed && <p role="status">Could not watch account changes. Close and reopen the profile.</p>}
      {state.busy && <p role="status">Loading profile…</p>}
      {state.notice && !watching?.failed && <p role="status">{state.notice}</p>}
      {state.value && available && watching?.watching && <Observations profile={state.value.profile} />}
    </div>
    <footer><button type="button" onClick={close}>Close profile</button>
      <button type="button" disabled={!available || !watching?.watching || state.busy} onClick={() => void currentWatch?.read()}>Refresh profile</button></footer>
  </dialog>;
}
