import { useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { AccountSummary, CoreClient, PluginSummary, ThreadKey, TopicSummary } from "../../core";
import { useLocale } from "../../i18n";
import { topicColors, topicManagementFor, topicWriteAccess, validTopicId, validTopicTitle, type TopicAction } from "./topicManagement";
import type { topicPages } from "./topics";
import { threadId } from "./shared";

export function TopicManagementPanel({ client, thread, account, plugin, remoteAvailable, watching, pages, changed, select }: {
  client: CoreClient; thread: ThreadKey; account?: AccountSummary | null; plugin?: PluginSummary | null; remoteAvailable: boolean; watching: boolean;
  pages: ReturnType<typeof topicPages>; changed: () => void; select: (topic: TopicSummary) => void;
}) {
  const { t, renderNotice } = useLocale(), titleId = useId(), colorId = useId(), topicId = useId(), renameId = useId();
  const management = useMemo(() => topicManagementFor(client, thread), [client, threadId(thread)]);
  const state = useSyncExternalStore(management.subscribe, management.snapshot), page = pages.snapshot();
  const [selectedId, setSelectedId] = useState("");
  const access = topicWriteAccess(client, account, plugin, remoteAvailable), live = access.create || access.edit || access.pin;
  const validNow = useRef(false); useLayoutEffect(() => { validNow.current = live && watching; }, [live, watching]);
  useLayoutEffect(() => { management.invalidate(); return () => management.invalidate(); }, [management, pages, page.generation]);
  useLayoutEffect(() => { if (!live || !watching) management.invalidate(); }, [management, live, watching]);
  const topics = page.items.filter(topic => validTopicId(topic.thread.topicId));
  const selected = state.result?.topic.thread.topicId === selectedId ? state.result.topic : topics.find(topic => topic.thread.topicId === selectedId) ?? null;
  const proof = pages.proofFor(), targetProof = selected ? pages.proofFor(selected.thread.topicId!) : null;
  const colorLabels = ["Blue", "Yellow", "Purple", "Green", "Pink", "Red"];
  const rename = selected ? state.rename[selected.thread.topicId!] ?? selected.title : "";
  const allowed = watching && !state.busy && !page.busy;
  async function perform(action: TopicAction, context: string | null) {
    if (!allowed || !context || action.kind === "create" && !access.create || action.kind === "edit" && !access.edit || action.kind === "pin" && !access.pin) return;
    const generation = pages.snapshot().generation;
    const pending = management.perform(action, context, () => pages.consumeProof(context), () => validNow.current && pages.snapshot().generation === generation);
    changed(); await pending; changed();
  }
  const createAllowed = allowed && access.create && proof !== null && validTopicTitle(state.title) && (!state.unknownCreate || state.separateIntent);
  const result = state.result && management.resultForOpen();
  return <section className="topic-management" aria-label={t("Manage forum topics")}>
    <h3>{t("Manage forum topics")}</h3>
    <p>{t("Actions require a fresh remote page and native permission checks. Each page proof can be used once.")}</p>
    {!live && <p>{t("Topic management is unavailable for this account right now.")}</p>}
    {!proof && !targetProof && <p>{t("Reload remote topics explicitly to obtain a new action context.")}</p>}
    {state.notice && <p role="status">{renderNotice(state.notice)}</p>}
    {state.busy && <p role="status">{t("Applying topic action…")}</p>}
    {state.unknownCreate && <div className="topic-management-unknown" role="status">
      <p>{t("The topic may have been created. Reloading or finding the same title cannot confirm this request.")}</p>
      {state.unknownTitle !== null && <p dir="auto">{t("Submitted title:")} <span>{state.unknownTitle}</span></p>}
      <p>{t("A separate creation could create a duplicate. No retry is performed automatically.")}</p>
      {!state.separateIntent && <button type="button" disabled={!allowed} onClick={() => management.separateCreation()}>{t("Start a separate creation")}</button>}
    </div>}
    <form className="topic-management-form" onSubmit={event => { event.preventDefault(); if (createAllowed) void perform({ kind: "create", title: state.title, color: state.color }, proof); }}>
      <label htmlFor={titleId}>{t("New topic title")}</label><input id={titleId} value={state.title} disabled={state.busy}
        onChange={event => management.editDraft({ title: event.target.value })} />
      {state.title !== "" && !validTopicTitle(state.title) && <p role="status">{t("Use a nonblank title of at most 128 UTF-8 bytes.")}</p>}
      <label htmlFor={colorId}>{t("Topic colour")}</label><select id={colorId} value={state.color} disabled={state.busy}
        onChange={event => management.editDraft({ color: Number(event.target.value) })}>{topicColors.map((color, index) => <option key={color} value={color}>{renderNotice(colorLabels[index])}</option>)}</select>
      <button type="submit" disabled={!createAllowed}>{state.separateIntent ? t("Create a separate topic") : t("Create topic")}</button>
    </form>
    <label htmlFor={topicId}>{t("Topic to manage")}</label><select id={topicId} value={selectedId} disabled={state.busy}
      onChange={event => setSelectedId(event.target.value)}><option value="">{t("Choose a listed topic")}</option>
      {topics.map(topic => <option key={topic.thread.topicId} value={topic.thread.topicId!}>{topic.title || t("Unnamed topic")}</option>)}</select>
    {selected && <div className="topic-management-target">
      <form className="topic-management-form" onSubmit={event => { event.preventDefault(); if (allowed && access.edit && targetProof && validTopicTitle(rename)) void perform({ kind: "edit", topic: selected, patch: { title: rename } }, targetProof); }}>
        <label htmlFor={renameId}>{t("Topic title")}</label><input id={renameId} value={rename} disabled={state.busy}
          onChange={event => management.renameDraft(selected.thread.topicId!, event.target.value)} />
        <button type="submit" disabled={!allowed || !access.edit || !targetProof || !validTopicTitle(rename)}>{t("Rename topic")}</button>
      </form>
      <div className="message-action-buttons">
        <button type="button" disabled={!allowed || !access.edit || !targetProof} onClick={() => void perform({ kind: "edit", topic: selected, patch: { closed: !selected.closed } }, targetProof)}>{selected.closed ? t("Reopen topic") : t("Close topic")}</button>
        <button type="button" disabled={!allowed || !access.pin || !targetProof} onClick={() => void perform({ kind: "pin", topic: selected, pinned: !selected.pinned }, targetProof)}>{selected.pinned ? t("Unpin topic") : t("Pin topic")}</button>
        {selected.thread.topicId === "1" && <button type="button" disabled={!allowed || !access.edit || !targetProof}
          onClick={() => void perform({ kind: "edit", topic: selected, patch: { hidden: !selected.hidden } }, targetProof)}>{selected.hidden ? t("Show General topic") : t("Hide General topic")}</button>}
      </div>
    </div>}
    {result && <div className="topic-management-result" role="status"><p>{t("Confirmed topic:")} <strong dir="auto">{result.title || t("Unnamed topic")}</strong></p>
      <p>{[result.isGeneral ? t("General") : null, result.closed ? t("Closed") : null, result.pinned ? t("Pinned") : null, result.hidden ? t("Hidden") : null].filter(Boolean).join(" · ")}</p>
      <button type="button" disabled={!watching || !live || state.busy} onClick={() => { const current = management.resultForOpen(); if (current && watching && live) select(current); }}>{t("Open confirmed topic")}</button></div>}
  </section>;
}
