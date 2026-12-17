import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { CoreClient, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { watchDiscovery } from "./discoveryReads";
import { canEditScheduledRow, scheduledMessagesFor, scheduledUnknownNotice, whenOnlineScheduledTime, type ScheduledAction } from "./scheduledMessages";
import { threadId } from "./shared";
import "./scheduled-messages.css";

export function ScheduledMessagesPanel({ client, thread, available, canEdit, canDelete, canSendNow, close }: {
  client: CoreClient; thread: ThreadKey; available: boolean; canEdit: boolean; canDelete: boolean; canSendNow: boolean; close: () => void;
}) {
  const { t, renderNotice, locale } = useLocale(), heading = useId(), textId = useId(), dateId = useId(), helpId = useId();
  const dialog = useRef<HTMLDialogElement>(null), allowed = useRef(available), confirmButton = useRef<HTMLButtonElement>(null), origin = useRef<HTMLElement | null>(null);
  const refreshButton = useRef<HTMLButtonElement>(null), closeButton = useRef<HTMLButtonElement>(null);
  const initialFocusPending = useRef(true), interacted = useRef(false), restoreOriginFocus = useRef(false);
  const manager = useMemo(() => scheduledMessagesFor(client, thread), [client, threadId(thread)]);
  const state = useSyncExternalStore(manager.subscribe, manager.snapshot), [, render] = useState(0);
  const watch = useRef<ReturnType<typeof watchDiscovery> | null>(null);
  const [confirmation, setConfirmation] = useState<{ action: ScheduledAction; id: string } | null>(null);
  const watching = watch.current?.snapshot();
  useLayoutEffect(() => { allowed.current = available; if (!available) { manager.invalidate(); setConfirmation(null); } }, [available, manager]);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  useEffect(() => {
    const controller = watchDiscovery(client, thread.accountId, () => { manager.invalidate(); setConfirmation(null); }, () => render(value => value + 1), () => allowed.current, undefined, thread.chatId);
    watch.current = controller;
    return () => { controller.dispose(); if (watch.current === controller) watch.current = null; };
  }, [manager]);
  useLayoutEffect(() => {
    if (confirmation) confirmButton.current?.focus();
    else if (restoreOriginFocus.current) { restoreOriginFocus.current = false; origin.current?.focus(); }
  }, [confirmation]);
  const disabled = !available || !watching?.watching || state.busy;
  useLayoutEffect(() => {
    if (!watching?.watching || !initialFocusPending.current) return;
    initialFocusPending.current = false;
    // showModal initially focuses Close while Refresh waits for the watch.
    // Transfer that default focus once, preserving any deliberate interaction.
    if (!disabled && !interacted.current && document.activeElement === closeButton.current) refreshButton.current?.focus();
  }, [watching?.watching, disabled]);
  const row = manager.selected(), edit = manager.edit();
  const actionAllowed = (kind: ScheduledAction["kind"]) => !disabled && manager.canAct(kind)
    && (kind === "edit" ? canEdit : kind === "delete" ? canDelete : canSendNow);
  const editable = actionAllowed("edit");
  const showEditHelp = !!row && canEdit && canEditScheduledRow(row);
  function review(action: ScheduledAction) {
    if (!row || !actionAllowed(action.kind)) return;
    origin.current = document.activeElement as HTMLElement; setConfirmation({ action, id: row.scheduledId });
  }
  function cancel() { restoreOriginFocus.current = true; setConfirmation(null); }
  async function confirm() {
    const controller = watch.current;
    if (!confirmation || !controller || !actionAllowed(confirmation.action.kind) || manager.selected()?.scheduledId !== confirmation.id) return;
    const submitted = confirmation.action; setConfirmation(null);
    await manager.perform(submitted, () => allowed.current && controller.snapshot().watching);
  }
  function date(time: string | null) {
    if (time === null) return t("Planned time unavailable");
    if (time === whenOnlineScheduledTime) return t("When the recipient is online");
    return new Date(Number(time)).toLocaleString(locale);
  }
  return <dialog ref={dialog} className="account-dialog scheduled-messages-panel" aria-labelledby={heading}
    onPointerDownCapture={() => { interacted.current = true; }} onKeyDownCapture={() => { interacted.current = true; }}
    onCancel={event => { event.preventDefault(); if (confirmation) cancel(); else close(); }}>
    <header><h2 id={heading}>{t("Scheduled messages")}</h2></header>
    <div className="account-dialog-body">
      <p>{t("Whole-chat scheduled queue, including all topics.")}</p>
      <p>{t("Refresh explicitly to inspect the queue. Planned times use your device time zone.")}</p>
      {!watching?.watching && !watching?.failed && <p role="status">{t("Watching account changes…")}</p>}
      {watching?.failed && <p role="status">{t("Could not watch the scheduled source. Close and reopen this panel.")}</p>}
      {state.busy && <p role="status">{t("Checking scheduled queue action…")}</p>}
      {state.unknown && <p role="status" className="scheduled-unknown">{t(scheduledUnknownNotice)}</p>}
      {state.notice && <p role="status">{renderNotice(state.notice)}</p>}
      {state.loaded && !state.items.length && <p>{t("No scheduled messages were returned.")}</p>}
      <ul className="scheduled-message-list" aria-label={t("Whole-chat scheduled messages")}>{state.items.map(item => <li key={item.scheduledId}>
        <p dir="auto">{item.text ?? t("Message text unavailable")}</p><p>{date(item.scheduledAt)}</p>
        {item.mediaKind !== null && <p dir="auto">{item.mediaKind}</p>}
        {!item.canManage && !canEditScheduledRow(item) && <p>{t("This scheduled message is read-only.")}</p>}
        <button type="button" disabled={disabled || !!confirmation} aria-pressed={state.selectedId === item.scheduledId}
          onClick={() => manager.select(item.scheduledId)}>{t("Select scheduled message {id}", { id: item.scheduledId })}</button>
      </li>)}</ul>
      {row && <section className="scheduled-message-editor" aria-label={t("Selected scheduled message")}>
        <p>{t("Selected scheduled message {id}", { id: row.scheduledId })}</p>
        <label htmlFor={textId}>{t("Scheduled plain text")}</label>
        <textarea id={textId} dir="auto" value={state.text} disabled={!editable || !!confirmation} onChange={event => manager.draft({ text: event.target.value })} />
        {row.scheduledAt === whenOnlineScheduledTime ? <p>{date(row.scheduledAt)}</p> : <>
          <label htmlFor={dateId}>{t("Planned local date and time")}</label>
          <input id={dateId} type="datetime-local" step="1" aria-describedby={showEditHelp ? helpId : undefined} value={state.localTime} disabled={!editable || !!confirmation}
            onChange={event => manager.draft({ localTime: event.target.value })} />
        </>}
        {showEditHelp && <p id={helpId}>{t("Plain text: 1–4096 characters. A changed time must be at least one minute ahead.")}</p>}
        <div className="scheduled-message-actions">
          <button type="button" disabled={!editable || !edit || !!confirmation} onClick={() => edit && review(edit)}>{t("Review scheduled edit")}</button>
          <button type="button" disabled={!actionAllowed("delete") || !!confirmation} onClick={() => review({ kind: "delete" })}>{t("Delete scheduled message")}</button>
          <button type="button" disabled={!actionAllowed("sendNow") || !!confirmation} onClick={() => review({ kind: "sendNow" })}>{t("Send scheduled message now")}</button>
        </div>
      </section>}
      {confirmation && <section className="scheduled-confirmation" aria-label={t("Confirm scheduled action")}>
        <p>{t(confirmation.action.kind === "edit" ? "Apply the reviewed scheduled text and time changes?" : confirmation.action.kind === "delete" ? "Delete this scheduled message from the whole-chat queue?" : "Send this scheduled message now?")}</p>
        {confirmation.action.kind === "edit" && <><p dir="auto">{confirmation.action.text ?? row?.text}</p><p>{date(confirmation.action.scheduleAt ?? row?.scheduledAt ?? null)}</p>
          {confirmation.action.text !== null && <p>{t("Changing the text removes existing formatting and uses Telegram’s default link preview settings.")}</p>}</>}
        <button ref={confirmButton} type="button" disabled={!actionAllowed(confirmation.action.kind)} onClick={() => void confirm()}>{t("Confirm scheduled action")}</button>
        <button type="button" onClick={cancel}>{t("Cancel scheduled action")}</button>
      </section>}
    </div>
    <footer><button ref={closeButton} type="button" onClick={close}>{t("Close scheduled messages")}</button>
      <button ref={refreshButton} type="button" autoFocus disabled={disabled || !!confirmation} onClick={() => { const controller = watch.current; if (controller) void controller.read(() => manager.refresh(() => allowed.current && controller.snapshot().watching)); }}>{t("Refresh scheduled messages")}</button></footer>
  </dialog>;
}
