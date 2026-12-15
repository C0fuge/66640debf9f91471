import { useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreClient } from "../../core";
import { LOCAL_FOLDER_LIMIT, localFolderTitle, type LocalFolderEdit, type LocalFoldersView } from "../../core/localFolders";
import { useLocale } from "../../i18n";
import { failureCode } from "../thread/shared";

type Draft = LocalFolderEdit & { key: string };
const drafts = (view: LocalFoldersView): Draft[] => view.folders.map(folder => ({ ...folder, key: `saved:${folder.id}` }));

export function LocalFoldersPanel({ client, view, close, refreshed }: {
  client: CoreClient; view: LocalFoldersView; close: () => void; refreshed: () => void;
}) {
  const { t } = useLocale();
  const heading = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const add = useRef<HTMLButtonElement>(null);
  const serial = useRef(0);
  const pendingFocus = useRef<string | null>(null);
  const active = useRef(false);
  const saving = useRef(false);
  const [base, setBase] = useState(view);
  const [rows, setRows] = useState(() => drafts(view));
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<"conflict" | "failure" | null>(null);
  useLayoutEffect(() => {
    const element = dialog.current!;
    active.current = true;
    element.showModal();
    cancel.current?.focus();
    return () => { active.current = false; element.close(); };
  }, []);
  useLayoutEffect(() => {
    const key = pendingFocus.current;
    if (key === null) return;
    pendingFocus.current = null;
    const input = Array.from(dialog.current?.querySelectorAll<HTMLInputElement>("[data-folder-draft]") ?? [])
      .find(node => node.dataset.folderDraft === key);
    (input ?? add.current)?.focus();
  }, [rows]);

  function dismiss() {
    dialog.current?.close();
    close();
  }

  const outdated = view.revision !== base.revision;
  const changed = rows.length !== base.folders.length
    || rows.some((row, index) => row.id !== base.folders[index].id || row.title.trim() !== base.folders[index].title);
  const valid = rows.every(row => localFolderTitle(row.title));

  function move(index: number, offset: -1 | 1) {
    const next = [...rows];
    [next[index], next[index + offset]] = [next[index + offset], next[index]];
    pendingFocus.current = rows[index].key;
    setRows(next);
  }

  async function save() {
    if (!client.saveLocalFolders || saving.current || outdated || notice || !changed || !valid) return;
    saving.current = true;
    setBusy(true);
    try {
      const folders = rows.map(({ id, title }) => ({ id, title: title.trim() }));
      await client.saveLocalFolders({ revision: base.revision, folders });
      if (active.current) { refreshed(); dismiss(); }
    } catch (cause) {
      if (active.current) setNotice(failureCode(cause) === "conflict" ? "conflict" : "failure");
    } finally {
      saving.current = false;
      if (active.current) setBusy(false);
    }
  }

  async function reload() {
    if (!client.listLocalFolders || saving.current) return;
    saving.current = true;
    setBusy(true);
    try {
      const fresh = await client.listLocalFolders({});
      if (active.current) { setBase(fresh); setRows(drafts(fresh)); setNotice(null); refreshed(); }
    } catch {
      if (active.current) setNotice("failure");
    } finally {
      saving.current = false;
      if (active.current) setBusy(false);
    }
  }

  return <dialog ref={dialog} className="account-dialog local-folders-panel" aria-labelledby={heading}
    onCancel={event => { event.preventDefault(); if (!saving.current) dismiss(); }}>
    <header><h2 id={heading}>{t("Manage local folders")}</h2></header>
    <form className="account-dialog-body" onSubmit={event => { event.preventDefault(); void save(); }}>
      <fieldset disabled={busy || outdated || !!notice}>
        <legend>{t("Local folders")}</legend>
        <ul className="local-folder-drafts">{rows.map((row, index) => <li key={row.key}>
          <label className="account-field">{t("Folder title")}
            <input data-folder-draft={row.key} value={row.title} onChange={event => {
              const title = event.target.value;
              setRows(rows.map(item => item.key === row.key ? { ...item, title } : item));
            }} required aria-invalid={row.title.length > 0 && !localFolderTitle(row.title)}/>
          </label>
          <div className="local-folder-actions">
            <button type="button" disabled={index === 0} onClick={() => move(index, -1)}>{t("Move up")}</button>
            <button type="button" disabled={index === rows.length - 1} onClick={() => move(index, 1)}>{t("Move down")}</button>
            <button type="button" onClick={() => {
              pendingFocus.current = rows[index + 1]?.key ?? rows[index - 1]?.key ?? "";
              setRows(rows.filter(item => item.key !== row.key));
            }}>{t("Remove")}</button>
          </div>
        </li>)}</ul>
        <button ref={add} type="button" disabled={rows.length >= LOCAL_FOLDER_LIMIT} onClick={() => {
          const key = `draft:${++serial.current}`;
          pendingFocus.current = key;
          setRows([...rows, { id: null, key, title: "" }]);
        }}>{t("Add folder")}</button>
      </fieldset>
      {!valid && rows.some(row => row.title.length > 0 && !localFolderTitle(row.title)) && <p role="status">{t("Use a folder title of 1–128 characters.")}</p>}
      {(outdated || notice) && <div role="status">
        <p>{t(outdated || notice === "conflict" ? "Local folders changed. Reload them before editing." : "Could not save local folders. Check the current folders before trying again.")}</p>
        <button type="button" disabled={busy} onClick={() => void reload()}>{t("Discard edits and reload folders")}</button>
      </div>}
      <div className="local-folder-actions">
        <button ref={cancel} type="button" disabled={busy} onClick={dismiss}>{t("Cancel")}</button>
        <button type="submit" disabled={busy || outdated || !!notice || !changed || !valid}>{t(busy ? "Saving…" : "Save folders")}</button>
      </div>
    </form>
  </dialog>;
}
