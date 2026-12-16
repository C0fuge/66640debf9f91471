import { useEffect, useId, useRef, useState } from "react";
import { watchSnapshot } from "../components/watchSnapshot";
import type { CoreChange, CoreClient } from "../core";
import type { DownloadDestination } from "../core/downloadDestination";
import { useLocale } from "../i18n";
import { settingAnchor } from "./settingsSearch";

const destinationChanged = (change: CoreChange) => change.kind === "preferences" || change.kind === "reset";

export function DownloadDestinationSettings({ client }: { client: CoreClient }) {
  const { t } = useLocale();
  const heading = useId();
  const [view, setView] = useState<DownloadDestination>();
  const [readFailed, setReadFailed] = useState(false);
  const [updateFailed, setUpdateFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [reload, setReload] = useState(0);
  const updating = useRef(false);
  const revision = useRef(0);

  useEffect(() => {
    const read = client.getDownloadDestination;
    if (!read) return;
    return watchSnapshot(client, destinationChanged, async () => {
      const current = revision.current;
      const value = await read({}).catch(() => undefined);
      return { current, value };
    }, ({ current, value }) => {
      if (updating.current || current !== revision.current) return;
      if (value) setView(value);
      setReadFailed(!value);
    }, () => { if (!updating.current) setReadFailed(true); });
  }, [client, reload]);

  async function update(task: () => Promise<DownloadDestination>) {
    if (!view || readFailed || updating.current) return;
    updating.current = true;
    ++revision.current;
    setBusy(true);
    setUpdateFailed(false);
    try { setView(await task()); }
    catch { setUpdateFailed(true); }
    finally {
      ++revision.current;
      updating.current = false;
      setBusy(false);
      setReload(value => value + 1);
    }
  }

  const choose = client.chooseDownloadFolder;
  const clear = client.clearDownloadFolder;
  const setAsk = client.setAskDownloadPath;
  return <section className="preferences-storage-control" aria-labelledby={heading} aria-busy={busy} {...settingAnchor("download-folder")}>
    <h3 id={heading}>{t("Download folder")}</h3>
    {!view && !readFailed && <p role="status">{t("Reading download settings…")}</p>}
    {readFailed && <p role="status">{t("Could not read the download settings.")} <button type="button" onClick={() => {
      setReadFailed(false);
      setReload(value => value + 1);
    }}>{t("Retry")}</button></p>}
    {view && <>
      <p>{view.folder ? <><bdi>{view.folder.name}</bdi>{view.folder.available ? null : ` · ${t("Folder unavailable")}`}</>
        : t("No download folder selected.")}</p>
      <div className="preferences-storage-actions">
        {view.chooseFolder && choose && <button type="button" disabled={busy || readFailed} onClick={event => {
          if (event.nativeEvent.isTrusted) void update(() => choose({}));
        }}>{t("Choose download folder")}</button>}
        {view.folder && clear && <button type="button" disabled={busy || readFailed} onClick={() => void update(() => clear({}))}>
          {t("Clear download folder")}
        </button>}
      </div>
      {setAsk && <label className="preferences-check" {...settingAnchor("ask-download-path")}>
        <input type="checkbox" checked={view.askEveryTime} disabled={busy || readFailed} onChange={event => {
          const enabled = event.currentTarget.checked;
          void update(() => setAsk({ enabled }));
        }}/>{t("Ask where to save each file")}
      </label>}
    </>}
    {updateFailed && <p role="status">{t("Could not confirm the download setting change.")}</p>}
  </section>;
}
