import { useEffect, useId, useRef, useState } from "react";
import type { CacheCategory, CacheUsage, CoreChange, CoreClient } from "../core";
import { useLocale } from "../i18n";
import { watchSnapshot } from "../components/watchSnapshot";
import { defaultMediaCacheMiB, maximumMediaCacheMiB, validMediaCacheMiB } from "./model";
import { settingAnchor } from "./settingsSearch";

const categories = [
  ["thumbnails", "thumbnailsBytes", "Thumbnails", "Clear thumbnails"],
  ["downloads", "downloadsBytes", "Downloaded media", "Clear downloads"],
  ["profilePhotos", "profilePhotosBytes", "Profile photos", "Clear profile photos"],
] as const;
const changed = (event: CoreChange) =>
  event.kind === "cacheStorage" || event.kind === "inventory" || event.kind === "reset";

function size(value: string, locale: string) {
  const count = Number(value);
  const format = (number: number) => new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(number);
  if (count < 1024) return `${format(count)} B`;
  if (count < 1024 ** 2) return `${format(count / 1024)} KiB`;
  if (count < 1024 ** 3) return `${format(count / 1024 ** 2)} MiB`;
  return `${format(count / 1024 ** 3)} GiB`;
}

export function CacheSettings({ client, limit, edit }: {
  client: CoreClient;
  limit?: number;
  edit: (value: number) => void;
}) {
  const { t, locale } = useLocale();
  const heading = useId();
  const [usage, setUsage] = useState<CacheUsage>();
  const [readFailed, setReadFailed] = useState(false);
  const [reload, setReload] = useState(0);
  const [account, setAccount] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<"remaining" | "clearFailed" | "openFailed">();
  const action = useRef(false);

  useEffect(() => {
    const read = client.getCacheUsage;
    if (!read) return;
    return watchSnapshot(client, changed, () => read({}), value => {
      if (!action.current) setUsage(value);
      setReadFailed(false);
    }, () => {
      if (!action.current) setReadFailed(true);
    });
  }, [client, reload]);

  async function clear(category: CacheCategory) {
    if (action.current || !client.clearMediaCache) return;
    action.current = true;
    setBusy(true);
    setNotice(undefined);
    try {
      const updated = await client.clearMediaCache({ category });
      setUsage(updated);
      setReadFailed(false);
      if (updated.remaining) setNotice("remaining");
    } catch {
      setNotice("clearFailed");
      setReload(value => value + 1);
    } finally {
      action.current = false;
      setBusy(false);
    }
  }

  const folders = usage?.folders ?? [];
  const selected = folders.find(item => item.accountId === account) ?? folders[0];
  const openFolder = client.showAccountCacheFolder;
  return <section className="preferences-cache" aria-labelledby={heading} {...settingAnchor("storage-cache")}>
    <h3 id={heading}>{t("Storage usage")}</h3>
    <p>{t("Includes indexed message thumbnails, downloads, and avatars. Gallery photos, stickers, stories, and other unindexed files are outside these totals.")}</p>
    {!usage && !readFailed && <p role="status">{t("Checking cache sizes…")}</p>}
    {readFailed && <p role="status">{t("Could not read cache sizes.")}</p>}
    {usage && <dl className="preferences-cache-usage">
      {categories.map(([category, bytes, label, clearLabel]) =>
        <div key={category}><dt>{t(label)}</dt><dd>{size(usage[bytes], locale)}</dd>
          <dd><button type="button" disabled={busy || readFailed} onClick={() => void clear(category)}>{t(clearLabel)}</button></dd>
        </div>)}
      <div><dt>{t("Cache total")}</dt><dd>{size(usage.totalBytes, locale)}</dd></div>
    </dl>}
    <div className="preferences-cache-actions">
      <button type="button" disabled={busy} onClick={() => {
        setReadFailed(false);
        setReload(value => value + 1);
      }}>{t("Refresh sizes")}</button>
      {openFolder && selected && <>
        {folders.length > 1 && <select aria-label={t("Cache folder account")} value={selected.accountId}
          onChange={event => setAccount(event.target.value)}>
          {folders.map(folder => <option value={folder.accountId} key={folder.accountId}>{folder.name}</option>)}
        </select>}
        <button type="button" onClick={() => {
          setNotice(undefined);
          void openFolder(selected.accountId).catch(() => setNotice("openFailed"));
        }}>{t("Open cache folder")}</button>
      </>}
    </div>
    {notice && <p role="status">{t(notice === "remaining" ? "Some cache files are busy or changed. Try clearing them again."
      : notice === "clearFailed" ? "Could not clear this part of the cache." : "Could not open the cache folder.")}</p>}
    <label {...settingAnchor("cache-limit")}>{t("Download cache limit (MiB)")}
      <input type="number" inputMode="numeric" min={0} max={maximumMediaCacheMiB} step={1}
        value={limit ?? defaultMediaCacheMiB}
        onChange={event => {
          const value = event.currentTarget.valueAsNumber;
          if (validMediaCacheMiB(value)) edit(value);
        }}/>
    </label>
    <p>{t("Set 0 for no limit. The limit applies to verified downloads from bundled connectors. Older eligible files are removed first and can be downloaded again.")}</p>
  </section>;
}
