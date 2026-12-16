import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient } from "../../core";
import { type NotificationThread, validChatNotificationSound } from "../../core/chatNotifications";
import { useLocale } from "../../i18n";
import { useSnapshot } from "../useSnapshot";
import { failureCode } from "../thread/shared";

export function ChatNotificationSoundEditor({ client, thread }: { client: CoreClient; thread: NotificationThread }) {
  const { t } = useLocale();
  const { accountId, chatId } = thread;
  const [generation, setGeneration] = useState(0);
  const [busy, setBusy] = useState(false);
  const [issue, setIssue] = useState<"invalid" | "reload" | null>(null);
  const active = useRef(false), pending = useRef(false);
  const chooseButton = useRef<HTMLButtonElement>(null), reloadButton = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);
  useLayoutEffect(() => { active.current = true; return () => { active.current = false; }; }, []);
  const enabled = !!(client.getChatNotificationSound && client.chooseChatNotificationSound && client.resetChatNotificationSound);
  const read = useCallback(async () => {
    const target = { accountId, chatId, topicId: null } as const;
    try {
      const sound = await client.getChatNotificationSound?.({ thread: target });
      if (!validChatNotificationSound(sound, target)) throw { code: "unavailable" };
      return { generation, sound };
    } catch (error) {
      if (failureCode(error) === "unsupported") return null;
      throw error;
    }
  }, [client, accountId, chatId, generation]);
  const relevant = useCallback((change: CoreChange) => change.kind === "reset" || change.kind === "inventory"
    || change.kind === "account" && change.accountId === accountId
    || (change.kind === "chatInvalidated" || change.kind === "chatNotificationModeChanged")
      && change.accountId === accountId && change.chatId === chatId, [accountId, chatId]);
  const { data, error, retry } = useSnapshot(client, read, relevant, undefined, enabled);
  const sound = data?.generation === generation ? data.sound : null;
  const needsReload = error || issue === "reload";
  useLayoutEffect(() => {
    if (!restoreFocus.current || busy) return;
    const control = needsReload ? reloadButton.current : chooseButton.current;
    if (control) {
      restoreFocus.current = false;
      control.focus({ preventScroll: true });
    }
  }, [busy, needsReload, sound]);

  function reload() {
    restoreFocus.current = true;
    setIssue(null);
    setGeneration(value => value + 1);
    retry();
  }

  async function change(reset: boolean) {
    if (!sound || needsReload || pending.current || !client.chooseChatNotificationSound || !client.resetChatNotificationSound) return;
    pending.current = true;
    restoreFocus.current = true;
    setBusy(true);
    setIssue(null);
    const params = { thread: { accountId, chatId, topicId: null } as const, expectedRevision: sound.revision };
    try {
      const result = reset ? await client.resetChatNotificationSound(params) : await client.chooseChatNotificationSound(params);
      if (result === null && !reset) return;
      if (!validChatNotificationSound(result, params.thread) || result.customSound === reset) throw { code: "unavailable" };
      if (active.current) reload();
    } catch (cause) {
      if (active.current) setIssue(failureCode(cause) === "invalid_request" ? "invalid" : "reload");
    } finally {
      pending.current = false;
      if (active.current) setBusy(false);
    }
  }

  if (!enabled || data === null || (data === undefined && !error)) return null;
  return <fieldset className="chat-notification-mode" aria-busy={busy}>
    <legend>{t("Notification sound")}</legend>
    {sound && <p role="status">{t(sound.customSound ? "Custom sound" : "Default sound")}</p>}
    {issue === "invalid" && <p role="alert">{t("Choose a supported sound file.")}</p>}
    {needsReload ? <>
      <p role="status">{t("Could not confirm the notification sound. Reload to check it.")}</p>
      <button type="button" ref={reloadButton} disabled={busy} onClick={reload}>{t("Reload notification sound")}</button>
    </> : sound && <div className="chat-notification-sound-actions">
      <button type="button" ref={chooseButton} disabled={busy} onClick={() => void change(false)}>{t("Choose a sound…")}</button>
      {sound.customSound && <button type="button" disabled={busy} onClick={() => void change(true)}>{t("Use the default sound")}</button>}
    </div>}
  </fieldset>;
}
