import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient } from "../../core";
import { sameCategoryIds, validPersonCategories, type CategoryTarget, type PersonCategories } from "../../core/relationshipCategories";
import { useLocale, type MessageKey } from "../../i18n";
import { useSnapshot } from "../useSnapshot";
import { CategoryDot } from "./RelationshipCategoriesDialog";
import { categoryLabel, categorySaveNotice, relationshipChange, useRelationshipCategories } from "./categories";

type Draft = { expected: PersonCategories; selected: string[] };

export function PersonCategoryEditor({ client, target }: { client: CoreClient; target: CategoryTarget }) {
  if (!client.listPersonCategories || !client.setPersonCategories || !client.listRelationshipCategories) return null;
  const key = JSON.stringify([target.accountId, target.userId ?? null, target.chatId ?? null]);
  return <Editor key={key} client={client} target={target}/>;
}

function Editor({ client, target }: { client: CoreClient; target: CategoryTarget }) {
  const { t } = useLocale();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [accepted, setAccepted] = useState<{ previous: PersonCategories; reply: PersonCategories } | null>(null);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const mounted = useRef(false);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const { accountId, userId, chatId } = target;
  const read = useCallback(async () => {
    try {
      const result = await client.listPersonCategories?.(userId === undefined ? { accountId, chatId: chatId! } : { accountId, userId });
      if (!validPersonCategories(result)) throw { code: "unavailable" };
      return result;
    } catch (cause) {
      if (cause !== null && typeof cause === "object" && "code" in cause && cause.code === "not_found") return null;
      throw cause;
    }
  }, [client, accountId, userId, chatId]);
  const relevant = useCallback((change: CoreChange) => relationshipChange(change)
    || change.kind === "account" && change.accountId === accountId, [accountId]);
  const assignment = useSnapshot(client, read, relevant);
  const catalog = useRelationshipCategories(client);
  const current = accepted && accepted.previous === assignment.data ? accepted.reply : assignment.data;
  const categories = catalog.data?.categories;
  const changed = Boolean(draft && (!current || draft.expected.targetRevision !== current.targetRevision
    || !sameCategoryIds(draft.expected.categoryIds, current.categoryIds)
    || draft.selected.some(id => !categories?.some(category => category.id === id))));
  const reloadRequired = assignment.error || catalog.error || changed || notice === "Categories changed. Reload before saving."
    || notice === "Could not confirm the save. Reload categories to see what was stored.";
  const selected = draft?.selected ?? current?.categoryIds ?? [];
  const canEdit = Boolean(current && categories && !reloadRequired && !busy);
  const dirty = Boolean(draft && !sameCategoryIds(draft.selected, draft.expected.categoryIds));

  function toggle(id: string) {
    if (!current || !canEdit) return;
    setNotice(null);
    setDraft({ expected: draft?.expected ?? current,
      selected: selected.includes(id) ? selected.filter(value => value !== id) : [...selected, id] });
  }
  function reload() {
    setNotice(null);
    setDraft(null);
    setAccepted(null);
    assignment.retry();
    catalog.retry();
  }
  async function save() {
    if (!client.setPersonCategories || !assignment.data || !draft || !dirty || !canEdit || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setNotice(null);
    try {
      const reply = await client.setPersonCategories({
        ...target, categoryIds: draft.selected, expectedCategoryIds: draft.expected.categoryIds,
        expectedTargetRevision: draft.expected.targetRevision,
      });
      if (mounted.current) {
        setAccepted({ previous: assignment.data, reply });
        setDraft(null);
        assignment.retry();
      }
    } catch (cause) {
      if (mounted.current) setNotice(categorySaveNotice(cause));
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  return <fieldset className="relationship-fields person-categories">
    <legend>{t("Contact categories")}</legend>
    {changed && <p role="status">{t("Categories changed. Reload before saving.")}</p>}
    {notice && <p role="status">{t(notice)}</p>}
    {assignment.error || catalog.error ? <p role="status">{t("Could not load categories.")}</p>
      : current === null ? <p>{t("Categories are available for contacts saved in this app.")}</p>
      : !current || !categories ? <p role="status">{t("Loading categories…")}</p>
      : categories.length === 0 ? <p>{t("No relationship categories yet.")}</p>
      : <div className="relationship-tags">{categories.map(category => <label className="relationship-check" key={category.id}>
        <input type="checkbox" checked={selected.includes(category.id)} disabled={!canEdit}
          onChange={() => toggle(category.id)}/>
        <CategoryDot color={category.color}/><span dir="auto">{categoryLabel(category.name, t)}</span>
      </label>)}</div>}
    {reloadRequired ? <button type="button" disabled={busy} onClick={reload}>{t("Reload categories")}</button>
      : current && !!categories?.length && <button type="button" disabled={!canEdit || !dirty} onClick={() => void save()}>
        {t(busy ? "Saving…" : "Save contact categories")}
      </button>}
  </fieldset>;
}
