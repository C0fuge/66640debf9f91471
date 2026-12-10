import { useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreClient } from "../../core";
import {
  MAX_RELATIONSHIP_CATEGORIES, MAX_RELATIONSHIP_NAME, relationshipRule, validRelationshipDraft,
  type RelationshipCategoryDraft, type RelationshipHours,
} from "../../core/relationshipCategories";
import { useLocale, type MessageKey } from "../../i18n";
import { categoryLabel, categorySaveNotice, useRelationshipCategories } from "./categories";
import "./relationships.css";

type Row = { key: string; value: RelationshipCategoryDraft };
type Editor = { revision: string; rows: Row[] };
const fallbackColor = "#9aa0a6";
const newColors = ["#e17076", "#7bc862", "#65aadd", "#a695e7", "#ee7aae", "#6ec9cb", "#faa774", "#e5ca77"];
const fallbackHours: RelationshipHours = { start: "22:00", end: "08:00" };

export function CategoryDot({ color }: { color: string | null }) {
  return <span aria-hidden="true" className="relationship-colour-dot" style={{ backgroundColor: color ?? fallbackColor }} />;
}

export function RelationshipCategoriesDialog({ client, close }: { client: CoreClient; close: () => void }) {
  const { t, locale } = useLocale();
  const heading = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const nextRow = useRef(0);
  const inFlight = useRef(false);
  const mounted = useRef(false);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const [busy, setBusy] = useState(false);
  const { data, error, retry } = useRelationshipCategories(client);
  const rows = editor?.rows ?? data?.categories.map(value => ({ key: value.id, value })) ?? [];
  const selected = rows.find(row => row.key === selectedKey) ?? rows[0];
  const index = selected ? rows.indexOf(selected) : -1;
  const stale = error || editor !== null && editor.revision !== data?.revision;
  const reloadRequired = stale || notice === "Categories changed. Reload before saving."
    || notice === "Could not confirm the save. Reload categories to see what was stored.";
  const canEdit = Boolean(data && !busy && !reloadRequired);
  const values = rows.map(row => ({ ...row.value, name: row.value.name.trim() }));
  const names = values.map(value => categoryLabel(value.name, t).toLocaleLowerCase(locale));
  const uniqueNames = new Set(values.map(value => value.name.toLocaleLowerCase())).size === values.length
    && new Set(names).size === names.length;
  const pending = { revision: editor?.revision ?? "", categories: values };
  const valid = uniqueNames && validRelationshipDraft(pending);
  const dirty = Boolean(editor && JSON.stringify(values) !== JSON.stringify(data?.categories));
  const removed = data?.categories.some(item => !values.some(value => value.id === item.id));

  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    mounted.current = true;
    return () => { mounted.current = false; element.close(); };
  }, []);

  function replace(next: Row[]) {
    if (!canEdit || !data) return;
    setNotice(null);
    setEditor({ revision: editor?.revision ?? data.revision, rows: next });
  }
  function update(change: Partial<RelationshipCategoryDraft>) {
    if (!selected) return;
    replace(rows.map(row => row.key === selected.key ? { ...row, value: { ...row.value, ...change } } : row));
  }
  function add() {
    const key = `draft-${++nextRow.current}`;
    replace([...rows, { key, value: {
      id: null, name: "", color: newColors[rows.length % newColors.length], rule: "notify", quietHours: null,
    } }]);
    setSelectedKey(key);
  }
  function move(step: -1 | 1) {
    const other = rows[index + step];
    if (!selected || !other) return;
    const next = [...rows];
    next[index] = other;
    next[index + step] = selected;
    replace(next);
  }
  function remove() {
    if (!selected) return;
    const next = rows.filter(row => row.key !== selected.key);
    replace(next);
    setSelectedKey(next[index]?.key ?? next[index - 1]?.key ?? null);
  }
  function reload() {
    setEditor(null);
    setSelectedKey(null);
    setNotice(null);
    retry();
  }
  async function save() {
    if (!client.saveRelationshipCategories || !canEdit || !dirty || !valid || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setNotice(null);
    try {
      await client.saveRelationshipCategories(pending);
      if (mounted.current) close();
    } catch (cause) {
      if (mounted.current) setNotice(categorySaveNotice(cause));
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  return <dialog ref={dialog} className="account-dialog relationship-dialog" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); event.stopPropagation(); if (!inFlight.current) close(); }}>
    <header><h2 id={heading}>{t("Relationship categories")}</h2></header>
    <div className="account-dialog-body">
      {error ? <p role="status">{t("Could not load categories.")}</p>
        : !data ? <p role="status">{t("Loading categories…")}</p> : null}
      {stale && editor && <p role="status">{t("Categories changed. Reload before saving.")}</p>}
      {notice && <p role="status">{t(notice)}</p>}
      {data && <fieldset className="relationship-fields" disabled={!canEdit}>
        <legend>{t("Relationship categories")}</legend>
        {rows.length ? <ul className="relationship-order">{rows.map(row => <li key={row.key}>
          <button type="button" aria-pressed={selected?.key === row.key} onClick={() => setSelectedKey(row.key)}>
            <CategoryDot color={row.value.color}/><span dir="auto">{row.value.name.trim() ? categoryLabel(row.value.name, t) : t("New relationship category")}</span>
          </button>
        </li>)}</ul> : <p>{t("No relationship categories yet.")}</p>}
        <div className="relationship-actions">
          <button type="button" disabled={rows.length >= MAX_RELATIONSHIP_CATEGORIES} onClick={add}>{t("Add relationship category")}</button>
          {selected && <>
            <button type="button" disabled={index === 0} onClick={() => move(-1)}>{t("Move up")}</button>
            <button type="button" disabled={index === rows.length - 1} onClick={() => move(1)}>{t("Move down")}</button>
            <button type="button" onClick={remove}>{t("Remove relationship category")}</button>
          </>}
        </div>
        {selected && <div className="relationship-editor">
          <label>{t("Category name")}<input type="text" dir="auto" maxLength={MAX_RELATIONSHIP_NAME * 2}
            autoComplete="off" value={selected.value.name} onChange={event => update({ name: event.target.value })}/></label>
          <div className="relationship-colour">
            <label>{t("Category colour")}<input type="color" value={selected.value.color ?? fallbackColor}
              onChange={event => update({ color: event.target.value })}/></label>
            <button type="button" disabled={selected.value.color === null}
              onClick={() => update({ color: null })}>{t("Use default category colour")}</button>
          </div>
          <label>{t("Notification rule")}<select aria-label={t("Notification rule")} value={selected.value.rule}
            onChange={event => { if (relationshipRule(event.target.value)) update({ rule: event.target.value }); }}>
            <option value="notify">{t("Use normal notification settings")}</option>
            <option value="silent">{t("Notify without sound")}</option>
            <option value="suppress">{t("Suppress notifications")}</option>
          </select></label>
          <label className="relationship-check">
            <input type="checkbox" checked={selected.value.quietHours !== null}
              onChange={event => update({ quietHours: event.target.checked ? fallbackHours : null })}/>
            {t("Category quiet hours")}
          </label>
          {selected.value.quietHours && <div className="relationship-time">
            <label>{t("Quiet hours start")}<input type="time" value={selected.value.quietHours.start}
              onChange={event => update({ quietHours: { ...selected.value.quietHours!, start: event.target.value } })}/></label>
            <label>{t("Quiet hours end")}<input type="time" value={selected.value.quietHours.end}
              onChange={event => update({ quietHours: { ...selected.value.quietHours!, end: event.target.value } })}/></label>
          </div>}
        </div>}
        {dirty && !valid && <p role="status">{t("Use distinct category names of up to 128 characters.")}</p>}
        {removed && <p>{t("Saving removes deleted categories from all contacts.")}</p>}
      </fieldset>}
    </div>
    <footer>
      {reloadRequired && <button type="button" disabled={busy} onClick={reload}>{t("Reload categories")}</button>}
      <button type="button" disabled={busy} onClick={close}>{t("Cancel")}</button>
      <button type="button" disabled={!canEdit || !dirty || !valid} onClick={() => void save()}>{t(busy ? "Saving…" : "Save categories")}</button>
    </footer>
  </dialog>;
}
