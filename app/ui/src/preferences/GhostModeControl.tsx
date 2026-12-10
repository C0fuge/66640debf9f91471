import { settingAnchor } from "./settingsSearch";
import { useCallback, useEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient, CoreOperations, GhostModeView } from "../core";
import { useLocale } from "../i18n";
import { useSnapshot } from "../components/useSnapshot";

const relevant = (event: CoreChange) => event.kind === "ghostMode" || event.kind === "inventory" || event.kind === "reset" || event.kind === "account";

type GhostClient = CoreClient & Pick<CoreOperations, "getGhostMode" | "setGhostMode">;
const pendingToggles = new WeakSet<GhostClient>();
export function hasGhostMode(client: CoreClient | undefined): client is GhostClient {
  return typeof client?.getGhostMode === "function" && typeof client?.setGhostMode === "function";
}

function useGhostMode(client: GhostClient) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const settled = useRef<GhostModeView | undefined>(undefined), pending = useRef(false);
  const read = useCallback(async () => {
    const value = await client.getGhostMode({});
    if (!pending.current) settled.current = undefined;
    return value;
  }, [client]);
  const { data, error, retry } = useSnapshot(client, read, relevant);
  const value = settled.current ?? data;
  async function toggle(enabled: boolean) {
    if (!value || error || pendingToggles.has(client)) return;
    pendingToggles.add(client);
    pending.current = true;
    setBusy(true);
    setFailed(false);
    try { settled.current = await client.setGhostMode({enabled}); }
    catch { setFailed(true); }
    finally { pendingToggles.delete(client); pending.current = false; setBusy(false); retry(); }
  }
  return {value, error, failed, busy, toggle, retry};
}

export function GhostModeShortcut({ client }: {client: GhostClient}) {
  const {value, error, toggle} = useGhostMode(client);
  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.repeat || !event.ctrlKey || !event.shiftKey
        || event.altKey || event.metaKey || event.key.toLowerCase() !== "g" || !value || error
        || document.querySelector("dialog[open]")) return;
      event.preventDefault();
      void toggle(!value.enabled);
    }
    window.addEventListener("keydown", shortcut);
    return () => window.removeEventListener("keydown", shortcut);
  }, [value, error, toggle]);
  return null;
}

export function GhostModeControl({ client }: {client: GhostClient}) {
  const { t } = useLocale();
  const {value, error, failed, busy, toggle, retry} = useGhostMode(client);
  return <section>
    <label className="preferences-check" {...settingAnchor("ghost")}><input type="checkbox" checked={value?.enabled ?? false} disabled={!value || error || busy}
      onChange={event => void toggle(event.currentTarget.checked)}/>{t("Ghost mode")}</label>
    <p>{t("Suppress read receipts and typing indicators across accounts.")}</p>
    {value?.enabled && value.limitedPlatforms.length > 0 && <p role="status">{t("You may still appear online on {platforms}.", {platforms:value.limitedPlatforms.join(", ")})}</p>}
    {value?.deliveryIncomplete && <p role="status">{t("Some platforms could not confirm the change.")}</p>}
    {(error || failed) && <p role="alert">{t(error ? "Could not read ghost mode." : "Could not update ghost mode.")} <button type="button" onClick={retry}>{t("Retry")}</button></p>}
  </section>;
}

export function ThreadGhostMode({client}: {client: GhostClient}) {
  const { t } = useLocale();
  const {value, error, failed, busy, toggle, retry} = useGhostMode(client);
  const detail = error ? t("Could not read ghost mode.") : failed ? t("Could not update ghost mode.")
    : value?.enabled && value.limitedPlatforms.length > 0
      ? t("You may still appear online on {platforms}.", {platforms:value.limitedPlatforms.join(", ")})
      : t("Ghost mode");
  return <button type="button" className="thread-action" aria-pressed={value?.enabled ?? false} title={detail}
    disabled={busy || !value && !error} onClick={() => error ? retry() : value && void toggle(!value.enabled)}>
    {t("Ghost mode")}
  </button>;
}
