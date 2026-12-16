import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { ComposerDraftReply } from "../../core/composerDraft";
import { earliestScheduleDelay, latestScheduledTime, validSchedulePlan } from "../../core/textSchedule";
import { useLocale } from "../../i18n";
import { MessagePreview } from "../../preferences/MessagePreview";
import { localScheduledTime, parseScheduledTime } from "../thread/scheduledMessages";
import { RichText } from "../thread/RichText";
import type { ScheduledDraft } from "./drafts";
import "../thread/scheduled-messages.css";

const minute = 60_000;
const roundedLocalMinute = (time: number) => localScheduledTime(String(Math.ceil(time / minute) * minute)).slice(0, 16);

export function PlannedSendTime({ scheduleAt }: { scheduleAt: string }) {
  const { locale } = useLocale();
  const result = new Date(Number(scheduleAt));
  return <time dateTime={result.toISOString()}>
    {new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "long" }).format(result)}
  </time>;
}

interface ReviewProps {
  title: string; enabled: boolean; close: () => void; confirm: (scheduleAt: string) => void;
}

export function ScheduleSendDialog({ label, title, enabled, close, confirm, children }: ReviewProps & { label: string; children: ReactNode }) {
  const { t } = useLocale();
  const heading = useId(), inputId = useId(), help = useId();
  const dialog = useRef<HTMLDialogElement>(null), input = useRef<HTMLInputElement>(null);
  const [local, setLocal] = useState(() => roundedLocalMinute(Date.now() + 60 * minute));
  const [now, setNow] = useState(Date.now);
  const selected = parseScheduledTime(local);
  const valid = validSchedulePlan(selected, now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element) return;
    element.showModal();
    input.current?.focus();
    return () => element.close();
  }, []);

  return <dialog ref={dialog} className="account-dialog scheduled-messages-panel schedule-text-dialog" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <header><h2 id={heading}>{label}</h2></header>
    <div className="account-dialog-body">
      <p dir="auto">{title || t("Conversation")}</p>
      <div className="scheduled-message-editor">
        <label htmlFor={inputId}>{t("Planned local date and time")}</label>
        <input ref={input} id={inputId} type="datetime-local" value={local} step="60" aria-describedby={help}
          min={roundedLocalMinute(now + earliestScheduleDelay)} max={localScheduledTime(latestScheduledTime).slice(0, 16)}
          onChange={event => { setLocal(event.target.value); setNow(Date.now()); }} />
        <p id={help}>{t("Choose a time at least one minute ahead. The time shown uses your device time zone.")}</p>
        {selected !== null && <p>{t("Scheduled for")} <PlannedSendTime scheduleAt={selected} /></p>}
      </div>
      {children}
    </div>
    <footer>
      <button type="button" onClick={close}>{t("Cancel")}</button>
      <button type="button" disabled={!enabled || !valid} onKeyDown={event => {
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      }} onClick={event => {
        if (event.nativeEvent.isTrusted && enabled && validSchedulePlan(selected)) confirm(selected);
      }}>{t("Confirm scheduled send")}</button>
    </footer>
  </dialog>;
}

export function ScheduledReplyPreview({ reply }: { reply: ComposerDraftReply }) {
  const { t, renderNotice } = useLocale();
  return <div className="composer-reply" aria-label={t("Selected reply")}>
    <div><strong>{t("Reply to message")}</strong><div dir="auto"><MessagePreview>
      {reply.previewLabel ? renderNotice(reply.previewLabel) : reply.preview}
    </MessagePreview></div></div>
  </div>;
}

export function ScheduleTextDialog({ draft, ...review }: ReviewProps & { draft: ScheduledDraft }) {
  const { t } = useLocale();
  return <ScheduleSendDialog {...review} label={t("Schedule message")}>
    {draft.reply && <ScheduledReplyPreview reply={draft.reply} />}
    <div className="scheduled-confirmation" dir="auto"><MessagePreview>
      <RichText text={draft.text} entities={draft.entities} />
    </MessagePreview></div>
  </ScheduleSendDialog>;
}
