import { useId, useState, useSyncExternalStore } from "react";
import type { AccountSummary, ChatSummary, CoreClient, PluginSummary } from "../../core";
import { useLocale } from "../../i18n";
import { notifyLocalHistory } from "../thread/historySignal";
import { threadId } from "../thread/shared";

type Phase = "sending" | "unknown";
const sessions = new WeakMap<CoreClient, ReturnType<typeof pollSends>>();
function pollSends() {
  const attempts = new Map<string, Phase>();
  const listeners = new Set<() => void>();
  function update(key: string, value: Phase | null) {
    if (value) attempts.set(key, value);
    else attempts.delete(key);
    listeners.forEach(listener => listener());
  }
  return {
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    phase(key: string) { return attempts.get(key) ?? null; },
    begin(key: string) {
      if (attempts.has(key) || attempts.size >= 64) return false;
      update(key, "sending");
      return true;
    },
    update,
  };
}
function session(client: CoreClient) {
  const previous = sessions.get(client);
  if (previous) return previous;
  const next = pollSends();
  sessions.set(client, next);
  return next;
}

function optionLimit(value: unknown): number {
  if (value === true) return 10;
  if (!value || typeof value !== "object" || Array.isArray(value)) return 0;
  if (!("max_options" in value)) return 10;
  const cap = value.max_options;
  return typeof cap === "number" && Number.isSafeInteger(cap) && cap >= 2 ? Math.min(cap, 10) : 0;
}
const validText = (value: string, chars: number, bytes: number) => value.trim().length > 0 && !value.includes("\0") &&
  Array.from(value).length <= chars && new TextEncoder().encode(value).length <= bytes;

export function PollComposer({ client, chat, account, plugin }: {
  client: CoreClient; chat: ChatSummary; account?: AccountSummary | null; plugin?: PluginSummary | null;
}) {
  const { t } = useLocale();
  const group = useId();
  const [open, setOpen] = useState(false);
  const [question, setQuestion] = useState("");
  const [options, setOptions] = useState(["", ""]);
  const [failed, setFailed] = useState(false);
  const { thread } = chat;
  const key = threadId(thread);
  const sends = session(client);
  const phase = useSyncExternalStore(sends.subscribe, () => sends.phase(key));
  const limit = optionLimit(plugin?.capabilities?.["polls.create"]);
  const accessible = limit >= 2 && typeof client.createPoll === "function" && account?.accountId === thread.accountId
    && (chat.isForum === true) === (thread.topicId !== null) && (thread.topicId === null || plugin?.capabilities?.topics === true)
    && ["dm", "group", "channel"].includes(chat.kind) && !thread.chatId.startsWith("local:");
  const enabled = accessible && chat.canPost !== false && account?.enabled === true && account.phase === "running"
    && account.state === "connected" && !account.reconnecting && plugin?.pluginId === account.pluginId && plugin?.phase === "running";
  const valid = validText(question, 300, 512) && options.length <= limit
    && options.every(option => validText(option, 100, 256)) && new Set(options.map(option => option.trim())).size === options.length;

  function close() {
    setOpen(false); setQuestion(""); setOptions(["", ""]); setFailed(false);
  }

  async function send() {
    const request = client.createPoll;
    if (!enabled || !valid || !request || !sends.begin(key)) return;
    setFailed(false);
    try {
      const answer = await request.call(client, { thread: { ...thread }, question, options: [...options] });
      if (answer !== null) throw { outcomeUnknown: true };
      sends.update(key, null);
      close();
      notifyLocalHistory(client, thread);
    } catch (error) {
      const definite = typeof error === "object" && error !== null && "code" in error
        && ["invalid_request", "not_found", "unsupported", "conflict"].includes(String(error.code))
        && (!("outcomeUnknown" in error) || error.outcomeUnknown !== true);
      sends.update(key, definite ? null : "unknown");
      setFailed(definite);
    }
  }

  if (phase === "unknown") return <div className="composer-warning" role="status">
    {t("The poll may have been sent. Check the conversation before creating another poll.")}
    <button type="button" onClick={() => { sends.update(key, null); close(); }}>{t("Dismiss")}</button>
  </div>;
  if (phase === "sending") return <p className="composer-status" role="status">{t("Sending poll…")}</p>;
  if (!accessible) return null;
  if (!open) return <button type="button" className="composer-disclosure" disabled={!enabled} onClick={() => setOpen(true)}>{t("Create poll")}</button>;
  return <form className="composer-poll" aria-label={t("Create poll")} onSubmit={event => { event.preventDefault(); void send(); }}>
    <span>{t("Anonymous poll · one answer per voter")}</span>
    <label htmlFor={`${group}-question`}>{t("Poll question")}</label>
    <input id={`${group}-question`} value={question} onChange={event => setQuestion(event.target.value)} maxLength={512} required dir="auto" />
    {options.map((option, index) => <label key={index}>
      {t("Option {number}", { number: index + 1 })}
      <input value={option} onChange={event => {
        const value = event.currentTarget.value;
        setOptions(rows => rows.map((row, i) => i === index ? value : row));
      }} maxLength={256} required dir="auto" />
    </label>)}
    <div className="composer-poll-actions">
      <button type="button" disabled={!enabled || options.length >= limit} onClick={() => setOptions(rows => [...rows, ""])}>{t("Add option")}</button>
      <button type="button" disabled={options.length <= 2} onClick={() => setOptions(rows => rows.slice(0, -1))}>{t("Remove last option")}</button>
      <button type="button" onClick={close}>{t("Cancel")}</button>
      <button type="submit" disabled={!enabled || !valid}>{t("Send poll")}</button>
    </div>
    {failed && <p role="alert">{t("Could not send this poll.")}</p>}
  </form>;
}
