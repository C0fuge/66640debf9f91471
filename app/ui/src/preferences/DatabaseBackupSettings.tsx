import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreClient } from "../core";
import { indexedCacheBackupAvailable, profileArchiveAvailable, type DatabaseBackupReceipt } from "../core/databaseBackup";
import { useLocale } from "../i18n";
import { settingAnchor } from "./settingsSearch";

type Format = "database" | "indexed" | "profile";
type Attempt = { operation: "create"; format: Format } | { operation: "restore"; format: Format | "sign-in" };
type Result = Attempt & (DatabaseBackupReceipt | { status: "failed" | "unknown" });

export function DatabaseBackupSettings({ client, appLockConfigured }: { client: CoreClient; appLockConfigured: boolean }) {
  const { t } = useLocale();
  const heading = useId();
  const reviewId = useId();
  const cacheDescription = useId();
  const sessionsDescription = useId();
  const credentialsDescription = useId();
  const appLockDescription = useId();
  const createWarning = useId();
  const restoreDescription = useId();
  const restoreWarning = useId();
  const indexedAvailable = indexedCacheBackupAvailable(client);
  const profileAvailable = profileArchiveAvailable(client);
  const [includeCache, setIncludeCache] = useState(false);
  const [includeSessions, setIncludeSessions] = useState(false);
  const [includeCredentials, setIncludeCredentials] = useState(false);
  const [includeAppLock, setIncludeAppLock] = useState(false);
  const [review, setReview] = useState<"ordinary" | "sign-in">();
  const [busy, setBusy] = useState<Attempt>();
  const [result, setResult] = useState<Result>();
  const running = useRef(false);
  const restoreOpener = useRef<HTMLButtonElement>(null);
  const reviewCancel = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => { if (review) reviewCancel.current?.focus(); }, [review]);
  useEffect(() => { if (!appLockConfigured) setIncludeAppLock(false); }, [appLockConfigured]);

  const createFormat = includeSessions || includeCredentials || includeAppLock || includeCache && profileAvailable ? "profile"
    : includeCache ? "indexed" : "database";
  const disabled = !!busy || !!review;
  const showCreateWarning = profileAvailable && !review && (includeSessions || includeCredentials);

  async function run(attempt: Attempt) {
    const creating = attempt.operation === "create";
    const requiredReview = creating ? undefined : attempt.format === "sign-in" ? "sign-in" : "ordinary";
    if (running.current || review !== requiredReview) return;
    if (creating && includeAppLock && !appLockConfigured) return;
    if (attempt.format === "indexed" && !indexedAvailable
      || (attempt.format === "profile" || attempt.format === "sign-in") && !profileAvailable) return;

    let request: (() => Promise<DatabaseBackupReceipt>) | undefined;
    switch (attempt.format) {
      case "database":
        request = creating ? client.createDatabaseBackup?.bind(client, {}) : client.restoreDatabaseBackup?.bind(client, {});
        break;
      case "indexed":
        request = creating ? client.createIndexedCacheBackup?.bind(client, {}) : client.restoreIndexedCacheBackup?.bind(client, {});
        break;
      case "profile":
        request = creating ? client.createProfileArchive?.bind(client, {
          includeCache, includeSessions, includeCredentials, ...(includeAppLock ? { includeAppLock: true } : {}),
        })
          : client.restoreProfileArchive?.bind(client, {});
        break;
      case "sign-in":
        request = client.restoreProfileArchiveWithSignInData?.bind(client, { confirmed: true });
        break;
    }
    if (!request) return;
    running.current = true;
    setReview(undefined);
    setBusy(attempt);
    setResult(undefined);
    try { setResult({ ...attempt, ...await request() }); }
    catch (cause) {
      const unknown = cause !== null && typeof cause === "object" && "outcomeUnknown" in cause && cause.outcomeUnknown === true;
      setResult({ ...attempt, status: unknown ? "unknown" : "failed" });
    } finally {
      running.current = false;
      setBusy(undefined);
    }
  }

  function closeReview() {
    setReview(undefined);
    requestAnimationFrame(() => { if (restoreOpener.current?.isConnected) restoreOpener.current.focus(); });
  }

  return <section className="preferences-storage-control" aria-labelledby={heading} {...settingAnchor("database-backup")}>
    <h3 id={heading}>{t("Database backup")}</h3>
    <div className="preferences-storage-actions">
      <button type="button" aria-describedby={showCreateWarning ? createWarning : undefined}
        disabled={disabled || includeAppLock && !appLockConfigured || createFormat === "profile" && !profileAvailable
        || createFormat === "indexed" && !indexedAvailable} onClick={event => {
        if (event.nativeEvent.isTrusted) void run({ operation: "create", format: createFormat });
      }}>{t(createFormat === "profile" ? "Create profile archive"
        : createFormat === "indexed" ? "Create backup archive" : "Create database backup")}</button>
      <button ref={restoreOpener} type="button" disabled={disabled} aria-expanded={!!review} aria-controls={reviewId}
        onClick={event => {
          if (event.nativeEvent.isTrusted && !running.current) { setResult(undefined); setReview("ordinary"); }
        }}>
        {t("Restore database backup")}
      </button>
    </div>
    {(indexedAvailable || profileAvailable) && <>
      <label className="preferences-check" {...settingAnchor("indexed-cache-backup")}>
        <input type="checkbox" checked={includeCache} disabled={disabled} aria-describedby={cacheDescription}
          onChange={event => setIncludeCache(event.currentTarget.checked)}/>{t("Include indexed media cache")}
      </label>
      <p id={cacheDescription}>{t("The archive includes verified downloaded media, thumbnails, and avatars.")}</p>
    </>}
    {profileAvailable && <>
      <label className="preferences-check" {...settingAnchor("profile-archive-sessions")}>
        <input type="checkbox" checked={includeSessions} disabled={disabled} aria-describedby={sessionsDescription}
          onChange={event => setIncludeSessions(event.currentTarget.checked)}/>{t("Include account sessions")}
      </label>
      <p id={sessionsDescription}>{t("Copies supported saved sessions so they can be transferred to another profile.")}</p>
      <label className="preferences-check" {...settingAnchor("profile-archive-credentials")}>
        <input type="checkbox" checked={includeCredentials} disabled={disabled} aria-describedby={credentialsDescription}
          onChange={event => setIncludeCredentials(event.currentTarget.checked)}/>{t("Include saved sign-in credentials")}
      </label>
      <p id={credentialsDescription}>{t("Copies supported sign-in credentials from the system keyring.")}</p>
      {appLockConfigured && <>
        <label className="preferences-check" {...settingAnchor("profile-archive-app-lock")}>
          <input type="checkbox" checked={includeAppLock} disabled={disabled} aria-describedby={appLockDescription}
            onChange={event => setIncludeAppLock(event.currentTarget.checked)}/>{t("Include App Lock passcode verifier")}
        </label>
        <p id={appLockDescription}>{t("Copies a passcode verifier into the unencrypted archive. The restored profile starts locked and uses the same passcode.")}</p>
      </>}
      {showCreateWarning && <p id={createWarning}>
        {t("This archive is unencrypted. Anyone who gets a copy may be able to sign in to your accounts.")}
      </p>}
    </>}
    {review && <div id={reviewId} className="preferences-storage-review">
      <p id={restoreDescription}>{t("Choose a backup and where to create a new profile. Accounts in the restored profile start disabled.")}</p>
      {review === "sign-in" && <p id={restoreWarning}>
        {t("Restore this archive only if you trust its source. It may contain reusable account sessions, saved credentials, or an App Lock passcode verifier.")}
        {" "}{t("If it contains a verifier, the restored profile starts locked and uses the same passcode.")}
      </p>}
      <div className="preferences-storage-actions">
        <button ref={reviewCancel} type="button" onClick={closeReview}>{t("Cancel")}</button>
        {review === "ordinary" ? <>
          <button type="button" onClick={event => {
            if (event.nativeEvent.isTrusted) void run({ operation: "restore", format: "database" });
          }}>{t("Choose backup and destination")}</button>
          {indexedAvailable && <button type="button" onClick={event => {
            if (event.nativeEvent.isTrusted) void run({ operation: "restore", format: "indexed" });
          }}>{t(profileAvailable ? "Choose cache archive and destination" : "Choose backup archive and destination")}</button>}
          {profileAvailable && <>
            <button type="button" onClick={event => {
              if (event.nativeEvent.isTrusted) void run({ operation: "restore", format: "profile" });
            }}>{t("Choose profile archive and destination")}</button>
            <button type="button" onClick={event => {
              if (event.nativeEvent.isTrusted && !running.current) setReview("sign-in");
            }}>{t("Restore archive with sign-in data or App Lock…")}</button>
          </>}
        </> : <button type="button" disabled={!profileAvailable} aria-describedby={`${restoreWarning} ${restoreDescription}`} onClick={event => {
          if (event.nativeEvent.isTrusted) void run({ operation: "restore", format: "sign-in" });
        }}>{t("Confirm and choose archive and destination")}</button>}
      </div>
    </div>}
    {busy && <p role="status">{t(busy.operation === "create"
      ? busy.format === "database" ? "Creating database backup…" : "Creating backup archive…"
      : busy.format === "database" ? "Restoring database backup…" : "Restoring backup archive…")}</p>}
    {result && <p role="status">
      {result.status === "cancelled" ? t("Backup operation cancelled.")
        : result.status === "created" ? t(result.format === "database" ? "Database backup created." : "Backup archive created.")
        : result.status === "restored" ? t(result.format !== "database" ? "Backup archive restored into {folder}. Accounts are disabled in this profile."
          : "Database restored into {folder}. Accounts are disabled in this profile.", { folder: result.directoryName })
        : result.status === "unknown" ? t("Could not confirm the backup operation. Check the selected location before trying again.")
        : t(result.operation === "create"
          ? result.format === "database" ? "Could not create the database backup." : "Could not create the backup archive."
          : result.format === "database" ? "Could not restore the database backup." : "Could not restore the backup archive.")}
      {(result.status === "created" || result.status === "restored") && !result.directorySynced
        && <> {t("Directory sync could not be confirmed.")}</>}
    </p>}
  </section>;
}
