import { useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreClient } from "../core";
import type { DatabaseBackupReceipt } from "../core/databaseBackup";
import { useLocale } from "../i18n";
import { settingAnchor } from "./settingsSearch";

type Operation = "create" | "restore";
type Result = DatabaseBackupReceipt | { status: "failed" | "unknown"; operation: Operation };

export function DatabaseBackupSettings({ client }: { client: CoreClient }) {
  const { t } = useLocale();
  const heading = useId();
  const reviewId = useId();
  const [review, setReview] = useState(false);
  const [busy, setBusy] = useState<Operation>();
  const [result, setResult] = useState<Result>();
  const running = useRef(false);
  const restoreOpener = useRef<HTMLButtonElement>(null);
  const reviewCancel = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => { if (review) reviewCancel.current?.focus(); }, [review]);

  async function run(operation: Operation) {
    const request = operation === "create" ? client.createDatabaseBackup : client.restoreDatabaseBackup;
    if (!request || running.current || operation === "restore" && !review) return;
    running.current = true;
    setReview(false);
    setBusy(operation);
    setResult(undefined);
    try { setResult(await request({})); }
    catch (cause) {
      const unknown = cause !== null && typeof cause === "object" && "outcomeUnknown" in cause && cause.outcomeUnknown === true;
      setResult({ status: unknown ? "unknown" : "failed", operation });
    } finally {
      running.current = false;
      setBusy(undefined);
    }
  }

  function closeReview() {
    setReview(false);
    requestAnimationFrame(() => { if (restoreOpener.current?.isConnected) restoreOpener.current.focus(); });
  }

  return <section className="preferences-storage-control" aria-labelledby={heading} {...settingAnchor("database-backup")}>
    <h3 id={heading}>{t("Database backup")}</h3>
    <div className="preferences-storage-actions">
      <button type="button" disabled={!!busy || review} onClick={event => {
        if (event.nativeEvent.isTrusted) void run("create");
      }}>{t("Create database backup")}</button>
      <button ref={restoreOpener} type="button" disabled={!!busy || review} aria-expanded={review} aria-controls={reviewId}
        onClick={event => {
          if (event.nativeEvent.isTrusted && !running.current) { setResult(undefined); setReview(true); }
        }}>
        {t("Restore database backup")}
      </button>
    </div>
    {review && <div id={reviewId} className="preferences-storage-review">
      <p>{t("Choose a backup and where to create a new profile. Accounts in the restored profile start disabled.")}</p>
      <div className="preferences-storage-actions">
        <button ref={reviewCancel} type="button" onClick={closeReview}>{t("Cancel")}</button>
        <button type="button" onClick={event => { if (event.nativeEvent.isTrusted) void run("restore"); }}>
          {t("Choose backup and destination")}
        </button>
      </div>
    </div>}
    {busy && <p role="status">{t(busy === "create" ? "Creating database backup…" : "Restoring database backup…")}</p>}
    {result && <p role="status">
      {result.status === "cancelled" ? t("Backup operation cancelled.")
        : result.status === "created" ? t("Database backup created.")
        : result.status === "restored" ? t("Database restored into {folder}. Accounts are disabled in this profile.", { folder: result.directoryName })
        : result.status === "unknown" ? t("Could not confirm the backup operation. Check the selected location before trying again.")
        : t(result.operation === "create" ? "Could not create the database backup." : "Could not restore the database backup.")}
      {(result.status === "created" || result.status === "restored") && !result.directorySynced
        && <> {t("Directory sync could not be confirmed.")}</>}
    </p>}
  </section>;
}
