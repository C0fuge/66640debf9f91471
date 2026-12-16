import { Fragment, useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient } from "../../core";
import {
  chatNotificationModes, isChatNotificationMode, notificationThreadKey, validChatNotificationView,
  type ChatNotificationMode, type NotificationModeView, type NotificationThread, type SetChatNotificationMode,
} from "../../core/chatNotifications";
import { useLocale, type MessageKey } from "../../i18n";
import { useSnapshot } from "../useSnapshot";
import { ChatNotificationSoundEditor } from "./ChatNotificationSoundEditor";
import "./notification-exceptions.css";

export const notificationModeLabel = {
  default: "Follow the general setting",
  always: "Always notify",
  never: "Never notify",
} satisfies Record<ChatNotificationMode, MessageKey>;

export function ChatNotificationEditor({ client, thread, focusOnLoad = false }: {
  client: CoreClient; thread: NotificationThread; focusOnLoad?: boolean;
}) {
  if (!client.getChatNotificationMode || !client.setChatNotificationMode) return null;
  return <Fragment key={notificationThreadKey(thread)}>
    <Editor client={client} thread={thread} focusOnLoad={focusOnLoad}/>
    <ChatNotificationSoundEditor client={client} thread={thread}/>
  </Fragment>;
}

function Editor({ client, thread, focusOnLoad }: { client: CoreClient; thread: NotificationThread; focusOnLoad: boolean }) {
  const { t } = useLocale();
  const field = useId();
  const { accountId, chatId } = thread;
  const [readGeneration, setReadGeneration] = useState(0);
  const [draft, setDraft] = useState<Omit<SetChatNotificationMode, "thread"> | null>(null);
  const [writeIssue, setWriteIssue] = useState<"conflict" | "uncertain" | null>(null);
  const [saved, setSaved] = useState<NotificationModeView | null>(null);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const mounted = useRef(false);
  const modeElement = useRef<HTMLSelectElement>(null);
  const reloadElement = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(focusOnLoad);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  const read = useCallback(async () => {
    const target = { accountId, chatId, topicId: null } as const;
    const value = await client.getChatNotificationMode?.({ thread: target });
    if (!validChatNotificationView(value, target)) throw { code: "unavailable" };
    return { readGeneration, mode: value.mode, revision: value.revision };
  }, [client, accountId, chatId, readGeneration]);
  const relevant = useCallback((change: CoreChange) => change.kind === "reset" || change.kind === "inventory"
    || change.kind === "account" && change.accountId === accountId
    || (change.kind === "chatInvalidated" || change.kind === "chatNotificationModeChanged")
      && change.accountId === accountId && change.chatId === chatId, [accountId, chatId]);
  const { data, error, retry } = useSnapshot(client, read, relevant);
  const current = data?.readGeneration === readGeneration ? data : undefined;
  const conflict = writeIssue === "conflict" || !busy && draft !== null && current !== undefined
    && (draft.expectedMode !== current.mode || draft.expectedRevision !== current.revision);
  const needsReload = error || writeIssue !== null || conflict;
  const canEdit = current !== undefined && !needsReload && !busy;
  const dirty = draft !== null && draft.mode !== draft.expectedMode;

  useLayoutEffect(() => {
    if (!restoreFocus.current || busy) return;
    if (needsReload && reloadElement.current) {
      reloadElement.current.focus();
      restoreFocus.current = false;
    } else if (canEdit && modeElement.current) {
      modeElement.current.focus();
      restoreFocus.current = false;
    }
  }, [busy, canEdit, needsReload]);

  function reload() {
    setDraft(null);
    setSaved(null);
    setWriteIssue(null);
    restoreFocus.current = true;
    retry();
    setReadGeneration(value => value + 1);
  }

  async function save() {
    if (!client.setChatNotificationMode || !canEdit || !dirty || !draft || pending.current) return;
    pending.current = true;
    setBusy(true);
    setSaved(null);
    restoreFocus.current = true;
    const target = { accountId, chatId, topicId: null } as const;
    try {
      const result = await client.setChatNotificationMode({ thread: target, ...draft });
      if (!validChatNotificationView(result, target, draft)) throw { code: "unavailable" };
      if (mounted.current) {
        setDraft(null);
        setSaved(result);
        setReadGeneration(value => value + 1);
      }
    } catch (cause) {
      if (mounted.current) {
        setWriteIssue(cause !== null && typeof cause === "object" && "code" in cause && cause.code === "conflict"
          ? "conflict" : "uncertain");
      }
    } finally {
      pending.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  return <fieldset className="chat-notification-mode" aria-busy={busy}>
    <legend>{t("Desktop notifications for this chat")}</legend>
    {error ? <p role="status">{t("Could not load the chat notification setting.")}</p>
      : conflict ? <p role="status">{t("The chat notification setting changed. Reload before saving.")}</p>
      : writeIssue ? <p role="status">{t("Could not confirm the chat notification setting. Reload to check it.")}</p>
      : current === undefined ? <p role="status">{t("Loading the chat notification setting…")}</p>
      : saved && saved.revision === current.revision && saved.mode === current.mode
        ? <p role="status">{t("Chat notification setting saved.")}</p> : null}
    {current !== undefined && <label htmlFor={field}>{t("Notification mode")}
      <select id={field} ref={modeElement} value={draft?.mode ?? current.mode} disabled={!canEdit} onChange={event => {
        if (!canEdit || !isChatNotificationMode(event.target.value)) return;
        setSaved(null);
        setDraft(event.target.value === current.mode ? null : {
          mode: event.target.value, expectedMode: current.mode, expectedRevision: current.revision,
        });
      }}>
        {chatNotificationModes.map(mode => <option value={mode} key={mode}>{t(notificationModeLabel[mode])}</option>)}
      </select>
    </label>}
    {needsReload
      ? <button type="button" ref={reloadElement} disabled={busy} onClick={reload}>{t("Reload notification mode")}</button>
      : current !== undefined && <button type="button" disabled={!canEdit || !dirty} onClick={() => void save()}>
        {t(busy ? "Saving…" : "Save notification mode")}
      </button>}
  </fieldset>;
}
