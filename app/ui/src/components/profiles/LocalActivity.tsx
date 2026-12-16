import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, ProfileSummary, ThreadKey } from "../../core";
import { nativeLastSeenIsVague, validLocalActivity, type LocalActivityKind, type LocalActivityView } from "../../core/localActivity";
import { useLocale, type MessageKey } from "../../i18n";
import { useTrackLastSeen } from "../../preferences/PreferencesProvider";
import { failureText } from "../thread/shared";

export type ActivityModel = { view: LocalActivityView | null; clear?: () => Promise<null> };

export function useLocalActivity(client: CoreClient, thread: ThreadKey, isDm: boolean): ActivityModel {
  const enabled = useTrackLastSeen() && isDm && thread.topicId === null;
  const { accountId, chatId } = thread;
  const scope = useMemo(() => enabled ? { accountId, chatId, topicId: null } : null,
    [client, enabled, accountId, chatId]);
  const [snapshot, setSnapshot] = useState<{ scope: ThreadKey; view: LocalActivityView } | null>(null);
  const refresh = useRef<{ scope: ThreadKey; run: () => void } | null>(null);

  useEffect(() => {
    if (!scope || !client.getLocalActivity) return;
    const read = client.getLocalActivity, thread = scope;
    let active = true, watching = false, reading = false, dirty = false, revision = 0;
    let stop: (() => void) | undefined;
    async function refreshView() {
      dirty = true;
      if (!watching || reading) return;
      reading = true;
      try {
        while (active && dirty) {
          dirty = false;
          const expected = revision;
          try {
            const result = await read({ thread });
            if (active && expected === revision) {
              setSnapshot(result && validLocalActivity(result, thread) ? { scope: thread, view: result } : null);
            }
          } catch {
            if (active && expected === revision) setSnapshot(null);
          }
        }
      } finally {
        reading = false;
      }
    }
    const handle = { scope, run: () => void refreshView() };
    void client.subscribe(change => {
      if (!active) return;
      if (change.kind === "reset" || change.kind === "storageUnavailable") {
        ++revision;
        setSnapshot(null);
        if (change.kind === "storageUnavailable") { watching = false; return; }
        watching = true;
        handle.run();
      } else if ((change.kind === "localActivityChanged" || change.kind === "account") && change.accountId === accountId) {
        handle.run();
      }
    }).then(unsubscribe => {
      if (!active) { unsubscribe(); return; }
      watching = true;
      stop = unsubscribe;
      refresh.current = handle;
      handle.run();
    }).catch(() => { if (active) setSnapshot(null); });
    return () => {
      active = false;
      stop?.();
      if (refresh.current === handle) refresh.current = null;
    };
  }, [scope, client, accountId]);

  const view = scope && snapshot?.scope === scope ? snapshot.view : null;
  const clear = client.clearLocalActivity;
  return {
    view,
    clear: view && clear ? async () => {
      if (refresh.current?.scope !== scope) throw { code: "conflict" };
      const { thread, userId, incarnation } = view;
      const result = await clear({ thread, userId, incarnation });
      if (refresh.current?.scope === scope) refresh.current.run();
      return result;
    } : undefined,
  };
}

export function useContactActivityStatus(view: LocalActivityView | null, nativeStatus = view?.status ?? null) {
  const { t, formatDate } = useLocale();
  const [, expire] = useState(0);
  const format = (at: string) => formatDate(Number(at), { dateStyle: "medium", timeStyle: "short" });
  const now = Date.now();
  const status: ProfileSummary["status"] = nativeStatus;
  const until = view && status?.state === "online" ? Number(status.until) : 0;
  useEffect(() => {
    const remaining = until - Date.now();
    if (remaining <= 0 || remaining > 2_147_483_647) return;
    const timer = setTimeout(() => expire(value => value + 1), remaining + 1);
    return () => clearTimeout(timer);
  }, [until]);
  if (!view) return null;
  if (status && !nativeLastSeenIsVague(status, now)) {
    if (status.state === "online") return t("Online");
    if (status.lastSeenAt) return t("Last seen {time}", { time: format(status.lastSeenAt) });
  }
  const latest = view.entries[0];
  return latest && Number(latest.at) <= now ? t("Last seen {time} (tracked)", { time: format(latest.at) }) : null;
}

const labels: Record<LocalActivityKind, MessageKey> = {
  online: "Came online",
  offline_was_online: "Went offline",
  typing: "Was typing",
  message: "Sent a message",
  edit: "Edited a message",
  read: "Read your messages",
  reaction: "Reacted",
};

export function LocalActivitySection({ model }: { model: ActivityModel }) {
  const { t, renderNotice, formatDate } = useLocale();
  const heading = useId();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const { view, clear } = model;
  if (!view) return null;
  async function clearHistory() {
    if (busy || !clear) return;
    setBusy(true);
    setNotice("");
    try { await clear(); }
    catch (error) { setNotice(failureText(error)); }
    finally { setBusy(false); }
  }
  return <section className="profile-local-activity" aria-labelledby={heading}>
    <div><h3 id={heading}>{t("Activity")}</h3>
      {clear && <button type="button" disabled={busy || view.entries.length === 0} onClick={() => void clearHistory()}>
        {t("Clear activity")}
      </button>}
    </div>
    {view.entries.length ? <ul>{view.entries.map(({ at, kind }, index) => {
      const date = new Date(Number(at));
      const options: Intl.DateTimeFormatOptions = { timeStyle: "short" };
      if (date.toDateString() !== new Date().toDateString()) options.dateStyle = "medium";
      return <li key={JSON.stringify([at, kind, index])}>{t(labels[kind])} · <time dateTime={date.toISOString()}>
        {formatDate(date, options)}
      </time></li>;
    })}</ul> : <p>{t("Nothing seen yet")}</p>}
    {notice && <p role="status">{renderNotice(notice)}</p>}
  </section>;
}

export function LocalContactProfile({ model, title, accountLabel, close }: {
  model: ActivityModel; title: string; accountLabel: string; close: () => void;
}) {
  const { t } = useLocale();
  const heading = useId(), dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  const status = useContactActivityStatus(model.view);
  return <dialog ref={dialog} className="account-dialog profile-card" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <header><h2 id={heading}>{t("User profile")}</h2></header>
    <div className="account-dialog-body">
      <p className="profile-context" dir="auto">{accountLabel}</p>
      <h3 dir="auto">{title}</h3>
      {status && <p className="profile-context">{status}</p>}
      <LocalActivitySection model={model}/>
    </div>
    <footer><button type="button" autoFocus onClick={close}>{t("Close profile")}</button></footer>
  </dialog>;
}
