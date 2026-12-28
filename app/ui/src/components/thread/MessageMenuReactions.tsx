import { RefreshCw, SmilePlus } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CoreClient, OrdinaryReactionKey, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { reactionKeyId, reactionKeyLabel, reactionSession, type ReactionPermissions, type ReactionPlan } from "./reactions";
import "./message-menu-reactions.css";

const commonEmoji: OrdinaryReactionKey[] = ["👍", "❤️", "🔥", "🥰", "🎉", "😁", "😢"]
  .map(emoji => ({ kind: "emoji", emoji }));

export function MessageMenuReactions({ client, thread, messageId, permissions }: {
  client: CoreClient;
  thread: ThreadKey;
  messageId: string;
  permissions: ReactionPermissions;
}) {
  const { t, renderNotice } = useLocale();
  const { accountId, chatId, topicId } = thread;
  const live = useRef(permissions);
  useLayoutEffect(() => { live.current = permissions; }, [permissions]);
  const session = useMemo(() => reactionSession(client, { accountId, chatId, topicId }, messageId, null, () => live.current),
    [client, accountId, chatId, topicId, messageId]);
  const [, redraw] = useState(0);
  const [choices, setChoices] = useState<OrdinaryReactionKey[]>([]);
  const [confirmation, setConfirmation] = useState<ReactionPlan | null>(null);
  const [notice, setNotice] = useState("");
  const nextFocus = useRef<"confirm" | "review" | "refresh" | null>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const reviewButton = useRef<HTMLButtonElement>(null);
  const refreshButton = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => () => session.invalidate(), [session]);
  useLayoutEffect(() => {
    const target = nextFocus.current;
    nextFocus.current = null;
    if (target === "confirm") confirmButton.current?.focus();
    else if (target === "review") reviewButton.current?.focus();
    else if (target === "refresh") refreshButton.current?.focus();
  });
  const expiresAt = session.context?.expiresAt;
  useEffect(() => {
    if (!expiresAt) return;
    const timer = setInterval(() => {
      if (session.context?.expiresAt !== expiresAt) { clearInterval(timer); return; }
      if (session.fresh) return;
      if (refreshButton.current?.parentElement?.contains(document.activeElement)) nextFocus.current = "refresh";
      session.invalidate();
      setConfirmation(null);
      setChoices([]);
      setNotice("This reaction view expired. Refresh explicitly.");
      clearInterval(timer);
    }, 1000);
    return () => clearInterval(timer);
  }, [expiresAt, session]);

  async function refresh() {
    if (session.busy || !permissions.refresh) return;
    setConfirmation(null);
    setChoices([]);
    setNotice("");
    const pending = session.refresh();
    redraw(value => value + 1);
    const result = await pending;
    if (result.stale) return;
    if (result.ok && session.canSet) {
      setChoices(session.snapshot?.items.filter(item => item.mine).map(item => item.key) ?? []);
    }
    setNotice(result.ok && session.canSet ? "" : result.error);
    redraw(value => value + 1);
  }

  async function replace() {
    if (!confirmation || !session.canSet || session.busy) return;
    nextFocus.current = "refresh";
    setConfirmation(null);
    const pending = session.replace(confirmation);
    redraw(value => value + 1);
    const result = await pending;
    if (result.stale) return;
    setNotice(result.error);
    redraw(value => value + 1);
  }

  const policy = session.context?.availability ?? null;
  const selected = choices.map(reactionKeyId);
  const keys = new Map((policy?.keys ?? commonEmoji).map(key => [reactionKeyId(key), key]));
  for (const key of choices) {
    if (!keys.has(reactionKeyId(key))) keys.set(reactionKeyId(key), key);
  }
  const reportedMax = policy?.maxPerMessage ?? null;
  const accountMax = reportedMax === null || BigInt(reportedMax) > 16n ? 16 : Number(reportedMax);
  const maximum = Math.min(16, accountMax, permissions.declaredMax ?? 16);
  const plan = session.plan(choices);
  const label = (key: OrdinaryReactionKey) => reactionKeyLabel(key, id => t("Custom emoji {id}", { id }));
  const list = (items: OrdinaryReactionKey[]) => items.map(key => <bdi key={reactionKeyId(key)}>{label(key)}</bdi>);
  return <div className="thread-menu-reactions" role="group" aria-label={t("Ordinary reactions")}>
    <button ref={refreshButton} type="button" role="menuitem" tabIndex={-1}
      className="thread-menu-reaction-refresh" aria-disabled={session.busy || !permissions.refresh || undefined}
      onClick={() => void refresh()}>
      {session.context ? <RefreshCw size={17} aria-hidden="true" /> : <SmilePlus size={19} aria-hidden="true" />} {t("Refresh reactions")}
    </button>
    {session.canSet && !confirmation && <>
      <div className="thread-menu-reaction-strip" role="group" aria-label={t("Build the complete new ordinary set")}>
        {[...keys].map(([id, key]) => {
          const checked = selected.includes(id);
          const blocked = !checked && (choices.length >= maximum && maximum !== 1 || maximum === 0
            || key.kind === "custom" && (!permissions.custom || policy?.keys === null));
          return <button key={id} type="button" role="menuitemcheckbox" tabIndex={-1} aria-checked={checked}
            aria-disabled={blocked || undefined} aria-label={label(key)} onClick={() => {
              if (!session.canSet || blocked) return;
              setChoices(current => checked ? current.filter(value => reactionKeyId(value) !== id)
                : maximum === 1 ? [key] : [...current, key]);
            }}><bdi data-custom={key.kind === "custom" || undefined}>{label(key)}</bdi></button>;
        })}
      </div>
      <button ref={reviewButton} type="button" role="menuitem" tabIndex={-1}
        aria-disabled={typeof plan === "string" || undefined} onClick={() => {
          if (typeof plan !== "string") {
            nextFocus.current = "confirm";
            setConfirmation(plan);
          }
        }}>{t("Review complete replacement")}</button>
    </>}
    {confirmation && <div className="thread-menu-reaction-review" role="group" aria-label={t("Complete-set confirmation")}>
      <p>{t("New complete set")}</p>
      {confirmation.keys.length > 0 ? <div>{list(confirmation.keys)}</div> : <p>{t("No ordinary choices will remain.")}</p>}
      <p>{t("Choices that will be removed")}</p>
      {confirmation.removed.length > 0 ? <div>{list(confirmation.removed)}</div> : <p>{t("No current ordinary choices will be removed.")}</p>}
      <button ref={confirmButton} type="button" role="menuitem" tabIndex={-1}
        aria-disabled={!session.canSet || session.busy || undefined} onClick={() => void replace()}>{t("Confirm replacement")}</button>
      <button type="button" role="menuitem" tabIndex={-1} onClick={() => {
        nextFocus.current = "review";
        setConfirmation(null);
      }}>{t("Back to choices")}</button>
    </div>}
    {(session.busy || notice) && <p className="thread-menu-reaction-notice" role="status">
      {session.busy ? t("Updating reactions…") : renderNotice(notice)}
    </p>}
  </div>;
}
