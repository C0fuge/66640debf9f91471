import { MessagePreview } from "../../preferences/MessagePreview";
import {PaidReactionControls} from "./PaidReactionControls";
import {ReactionEffect,type EffectTarget} from "./ReactionEffect";
import { useLocale } from "../../i18n";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, Message, OrdinaryReactionKey, PluginSummary, ReactionItem, ThreadKey } from "../../core";
import { isReactionItem, isReactionKey, reactionKeyId, reactionKeyLabel, reactionPermissions, reactionSession, type ReactionPlan } from "./reactions";
import { messageDate } from "./history";

export interface ReactionSelection { thread: ThreadKey; message: Message }
function Item({ item }: { item: ReactionItem }) {
  const { t, formatNumber, locale } = useLocale();
  const choice = item.mine === null ? t("your choice unknown") : item.mine ? t("your choice") : t("not your choice");
  const count = item.count === null ? t("count unknown") : formatNumber(BigInt(item.count));
  const compact = item.count && item.count.length > 3
    ? new Intl.NumberFormat(locale, { notation: "compact", maximumFractionDigits: 1 }).format(BigInt(item.count)) : null;
  return <span className="reaction-chip" data-mine={item.mine ?? "unknown"} title={count + " · " + choice}>
    <bdi data-kind={item.key.kind}>{reactionKeyLabel(item.key, id => t("Custom emoji {id}", { id }))}</bdi>
    {item.count === null ? <><span aria-hidden="true">–</span><span className="reaction-accessible">{count}</span></> : compact
      ? <><span aria-hidden="true">{compact}</span><span className="reaction-accessible">{count}</span></>
      : <span>{count}</span>}
    {item.mine === null && <span aria-hidden="true">?</span>}
    <span className="reaction-accessible">{choice}</span>
  </span>;
}
export function reactionSummaryDetails(client: CoreClient, plugin: PluginSummary | null | undefined, message: Message) {
  if (message.deleted || message.messageId.startsWith("local:") || ["sending", "failed"].includes(message.delivery ?? "")) return null;
  const cached = message.reactions;
  const cap = plugin?.capabilities;
  if (!cached && !(cap?.["reactions.set"] || cap?.["reactions.who"] || cap?.["paid.react"] || cap?.["reactions.effects"])) return null;
  return {
    cached,
    shown: cached?.items.filter(isReactionItem).slice(0, 8) ?? [],
    canOpen: typeof client.refreshMessageReactions === "function",
  };
}

export function ReactionSummary({ shown, disabled, open }: {
  cached: NonNullable<Message["reactions"]>; shown: ReactionItem[]; disabled: boolean; open?: () => void;
}) {
  const { t } = useLocale();
  if (!shown.length) return null;
  return <div className="reaction-summary">
    <span className="reaction-accessible">{t("Cached reactions · partial view")}</span>
    <ul>{shown.map(item => <li key={reactionKeyId(item.key)}><Item item={item} /></li>)}</ul>
    {open && <button type="button" disabled={disabled} aria-haspopup="dialog" title={t("Cached reactions · partial view") + " · " + t("View/refresh reactions")}
      aria-label={t("View/refresh reactions")} onClick={open} />}
  </div>;
}

export function ReactionPanel({ selection, client, plugin, account, unavailable, close }: {
  selection: ReactionSelection; client: CoreClient; plugin?: PluginSummary | null; account?: AccountSummary | null; unavailable: boolean; close: () => void;
}) {
  const { t, renderNotice, locale, formatDate, formatNumber } = useLocale();
  const dialog = useRef<HTMLDialogElement>(null), heading = useId();
  const [, render] = useState(0);
  const redraw = () => render(value => value + 1);
  const permissions = reactionPermissions(client, plugin, account, selection.thread,
    unavailable ? { ...selection.message, deleted: true } : selection.message);
  const live = useRef(permissions);
  useLayoutEffect(() => { live.current = permissions; });
  const session = useMemo(() => reactionSession(client, selection.thread, selection.message.messageId,
    selection.message.reactions ?? null, () => live.current), [client, selection]);
  const mounted = useRef(true);
  const [effect,setEffect]=useState<EffectTarget|null>(null);
  const [choices, setChoices] = useState<OrdinaryReactionKey[]>([]);
  const [literal, setLiteral] = useState("");
  const [notice, setNotice] = useState("Refresh explicitly to obtain a scoped view before replacing choices or loading reactors.");
  const [confirmation, setConfirmation] = useState<ReactionPlan | null>(null);
  useLayoutEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; session.invalidate(); }; }, [session]);
  useEffect(() => { if (!permissions.refresh) { session.invalidate(); setConfirmation(null); redraw(); } }, [permissions.refresh, session]);
  const expiresAt = session.context?.expiresAt;
  useEffect(() => {
    if (!expiresAt) return;
    const timer = setInterval(() => {
      if (session.context && !session.fresh) {
        session.invalidate(); setConfirmation(null); setNotice("This reaction view expired. Refresh explicitly."); clearInterval(timer);
      }
      redraw(); // Date.now is evaluated by the session on every redraw/action.
    }, 1000);
    return () => clearInterval(timer);
  }, [expiresAt, session]);

  async function refresh() {
    setConfirmation(null); setNotice("");
    const pending = session.refresh(); redraw();
    const result = await pending;
    if (!mounted.current || result.stale) return;
    if (result.ok) { setChoices([]); setLiteral(""); }
    setNotice(result.error); redraw();
  }
  async function replace(plan: ReactionPlan) {
    setConfirmation(null); setNotice("");
    const pending = session.replace(plan); redraw();
    const result = await pending;
    if (!mounted.current || result.stale) return;
    setNotice(result.error); redraw();
  }
  async function loadMore() {
    setNotice("");
    const pending = session.loadMore(); redraw();
    const result = await pending;
    if (!mounted.current || result.stale) return;
    setNotice(result.error); redraw();
  }
  function review(keys: OrdinaryReactionKey[]) {
    const plan = session.plan(keys);
    if (typeof plan === "string") setNotice(plan);
    else setConfirmation(plan);
  }
  function toggle(key: OrdinaryReactionKey) {
    setChoices(current => current.some(value => reactionKeyId(value) === reactionKeyId(key))
      ? current.filter(value => reactionKeyId(value) !== reactionKeyId(key)) : [...current, key]);
  }
  const extrasActive=permissions.refresh&&account?.accountId===selection.thread.accountId;
  const hasExtra=(cap:string)=>extrasActive&&(plugin?.capabilities?.[cap]===true||typeof plugin?.capabilities?.[cap]==="object"&&plugin.capabilities[cap]!==null);
  useEffect(()=>{setEffect(null);},[session.generation,unavailable]);
  const context = session.context, policy = context?.availability ?? null, snapshot = session.snapshot;
  const maximum = Math.min(16, permissions.declaredMax ?? 16, policy?.maxPerMessage === null || policy?.maxPerMessage === undefined
    ? 16 : Number(BigInt(policy.maxPerMessage) < 16n ? BigInt(policy.maxPerMessage) : 16n));
  const canChoose = session.canSet && !session.busy && !confirmation;
  const preview = session.plan(choices), clear = session.plan([]);
  const filterKeys = new Map([...(context?.snapshot?.items.map(item => item.key) ?? []), ...(policy?.keys ?? [])].map(key => [reactionKeyId(key), key]));
  const currentFilter = session.filter === null ? "all" : reactionKeyId(session.filter);
  const end = session.started && session.nextCursor === null;
  return <dialog ref={dialog} className="message-action-dialog reaction-panel" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); close(); }}>
    <h2 id={heading}>{t("Ordinary reactions")}</h2>
    {!unavailable && selection.message.text && <p className="reaction-caption" dir="auto"><MessagePreview>{selection.message.entities?.some(entity => entity?.type === "spoiler") ? t("Spoiler") : selection.message.text}</MessagePreview></p>}
    {unavailable && <p>{t("This message is no longer available for reaction operations.")}</p>}
    <p className="reaction-heading">{session.reported ? t("Reported ordinary reactions") : t("Cached or previous view · refresh required")}</p>
    {snapshot === null ? <p>{t("Reaction state is unknown. Missing state is not a known-empty selection.")}</p>
      : snapshot.items.length === 0 ? <p>{t("The snapshot reports no ordinary reactions.")}</p>
        : <ul className="reaction-state">{snapshot.items.map(item => <li key={reactionKeyId(item.key)}><Item item={item} /></li>)}</ul>}
    {context && <p className="reaction-detail">{session.fresh ? t("Scoped view expires at {time}.", { time: context.expiresAt !== null && messageDate(context.expiresAt, locale) ? formatDate(Number(context.expiresAt), { dateStyle: "medium", timeStyle: "short" }) : t("Unknown time") }) : t("This reaction view expired. Refresh explicitly.")}</p>}
    {policy && <p className="reaction-detail">{t("Account limit: {account}. Plugin limit: {plugin}. This panel supports at most 16 selected choices.", { account: policy.maxPerMessage === null ? t("unknown") : formatNumber(BigInt(policy.maxPerMessage)), plugin: permissions.declaredMax === null ? t("unavailable") : formatNumber(permissions.declaredMax) })}</p>}
    {policy === null && snapshot !== null && context && <p className="reaction-detail">{t("The reaction policy is unknown; replacement controls require an explicit successful refresh.")}</p>}
    {!confirmation && <>
      {policy && <fieldset disabled={!canChoose}><legend>{t("Build the complete new ordinary set")}</legend>
        <div className="reaction-options">
        {policy?.keys !== null && policy?.keys !== undefined && policy.keys.map(key => {
          const selected = choices.some(value => reactionKeyId(value) === reactionKeyId(key));
          return <label data-kind={key.kind} key={reactionKeyId(key)}><input type="checkbox" checked={selected}
            disabled={!canChoose || !selected && choices.length >= maximum || key.kind === "custom" && !permissions.custom} onChange={() => toggle(key)} />
            <bdi>{reactionKeyLabel(key, id => t("Custom emoji {id}", { id }))}</bdi>{key.kind === "custom" && !permissions.custom && <span> {t("· custom selection unavailable")}</span>}</label>;
        })}
        </div>
        {policy?.keys === null && <div className="reaction-literal">
          <label>{t("Literal emoji sequence")}<input value={literal} onChange={event => setLiteral(event.target.value)} maxLength={128} /></label>
          <button type="button" disabled={!canChoose || choices.length >= maximum} onClick={() => {
            const key: OrdinaryReactionKey = { kind: "emoji", emoji: literal };
            if (!isReactionKey(key)) setNotice("Enter a nonempty emoji sequence of at most 128 UTF-8 bytes.");
            else if (choices.some(value => reactionKeyId(value) === reactionKeyId(key))) setNotice("That exact sequence is already selected.");
            else { setChoices(current => [...current, key]); setLiteral(""); }
          }}>{t("Add to complete set")}</button>
          {choices.map(key => <button type="button" key={reactionKeyId(key)} onClick={() => toggle(key)}>{t("Remove")} <bdi>{reactionKeyLabel(key, id => t("Custom emoji {id}", { id }))}</bdi></button>)}
        </div>}
        <p>{t("Only listed custom emoji can be selected here. Selecting a checkbox sends nothing.")}</p>
      </fieldset>}
      <div className="message-action-buttons">
        <button type="button" className="dialog-primary" disabled={typeof preview === "string"} onClick={() => review(choices)}>{t("Review complete replacement")}</button>
        <button type="button" disabled={typeof clear === "string"} onClick={() => review([])}>{t("Clear ordinary set")}</button>
      </div>
    </>}
    {confirmation && <section className="reaction-confirmation" aria-label={t("Complete-set confirmation")}>
      <h3>{t("Replace all current ordinary reaction choices")}</h3>
      <p>{t("Review every selected and removed ordinary choice before confirming.")}</p>
      <strong>{t("New complete set")}</strong>
      {confirmation.keys.length ? <ul>{confirmation.keys.map(key => <li key={reactionKeyId(key)}><bdi>{reactionKeyLabel(key, id => t("Custom emoji {id}", { id }))}</bdi></li>)}</ul> : <p>{t("No ordinary choices will remain.")}</p>}
      <strong>{t("Choices that will be removed")}</strong>
      {confirmation.removed.length ? <ul>{confirmation.removed.map(key => <li key={reactionKeyId(key)}><bdi>{reactionKeyLabel(key, id => t("Custom emoji {id}", { id }))}</bdi></li>)}</ul> : <p>{t("No current ordinary choices will be removed.")}</p>}
      <div className="message-action-buttons"><button type="button" onClick={() => setConfirmation(null)}>{t("Back to choices")}</button>
        <button type="button" className="dialog-primary" disabled={!session.canSet || session.busy} onClick={() => void replace(confirmation)}>{t("Confirm replacement")}</button></div>
    </section>}
    {hasExtra("paid.react")&&client.getPaidReactionBalance&&client.refreshMessagePaidReaction&&client.sendMessagePaidReaction&&<PaidReactionControls key={JSON.stringify([selection.thread,selection.message.messageId])} client={client} thread={selection.thread} messageId={selection.message.messageId} available={!!extrasActive&&!unavailable}/>}
    {hasExtra("reactions.effects")&&client.openMessageReactionEffect&&client.cachedMediaSource&&<section aria-label={t("Reaction effects")}>
      <h3>{t("Reaction effects")}</h3>
      <p>{t("Refresh reactions, then choose a reported reaction to open its Telegram effect.")}</p>
      {[...filterKeys].filter(([,key])=>key.kind==="emoji").slice(0,32).map(([id,key])=><button type="button" key={id} disabled={!session.fresh||session.busy||!!confirmation||!!effect} onClick={()=>{
        const proof=session.context;if(!session.fresh||!proof?.contextToken)return;
        setEffect({thread:{...selection.thread},messageId:selection.message.messageId,sessionId:proof.sessionId,contextToken:proof.contextToken,key:structuredClone(key)});
      }}>{t("View effect")} <bdi>{reactionKeyLabel(key)}</bdi></button>)}
      {effect&&<ReactionEffect client={client} target={effect} available={!!extrasActive&&!unavailable&&session.fresh} close={()=>setEffect(null)}/>}
    </section>}
    <section className="reaction-reactors" aria-label={t("Reactor metadata")}>
      <h3>{t("Reactor metadata")}</h3>
      <label>{t("Reaction filter")}<select aria-label={t("Reaction filter")} value={currentFilter} disabled={!session.canWho || !!confirmation} onChange={event => {
        const key = event.target.value === "all" ? null : filterKeys.get(event.target.value);
        if (key !== undefined) { session.chooseFilter(key); redraw(); }
      }}><option value="all">{t("All ordinary reactions")}</option>
        {[...filterKeys].map(([id, key]) => <option key={id} value={id}>{reactionKeyLabel(key, id => t("Custom emoji {id}", { id }))}</option>)}
      </select></label>
      <ul>{session.reactors.map((item, index) => <li key={index}><span dir="auto">{item.name || t("User {id}", { id: item.userId })}</span> · <bdi>{reactionKeyLabel(item.key, id => t("Custom emoji {id}", { id }))}</bdi>
        {item.at !== null && <span> · {messageDate(item.at, locale) ? formatDate(Number(item.at), { dateStyle: "medium", timeStyle: "short" }) : t("Unknown time")}</span>}</li>)}</ul>
      {session.viewLimit && !session.canLoadMore && !end && <p>{t("Reactor view limit reached. Refresh explicitly for a fresh view; more results may exist.")}</p>}
      <button type="button" disabled={!session.canLoadMore || !!confirmation}
        onClick={() => void loadMore()}>{session.started ? t("Load more reactors") : t("Load reactors")}</button>
    </section>
    {session.busy ? <p role="status">{t("Updating reactions…")}</p> : notice && <p role="status">{renderNotice(notice)}</p>}
    <div className="message-action-buttons"><button type="button" onClick={close}>{t("Close panel")}</button>
      <button type="button" className="dialog-primary" disabled={!permissions.refresh || session.busy || !!confirmation} onClick={() => void refresh()}>{t("Refresh reactions")}</button></div>
  </dialog>;
}
