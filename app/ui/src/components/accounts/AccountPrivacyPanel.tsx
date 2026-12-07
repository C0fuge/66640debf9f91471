import { useCallback, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import type { AccountSummary, CoreChange, CoreClient, CoreOperations, PluginSummary, PrivacyValue } from "../../core";
import { useLocale, type MessageKey } from "../../i18n";
import { useSnapshot } from "../useSnapshot";
import { AccountDialog } from "./AccountDialog";

const labels: Record<string, MessageKey> = {
  phone_number: "Phone number",
  added_by_phone: "Find me by phone number",
  last_seen: "Last seen and online",
  profile_photo: "Profile photos",
  forwards: "Link to my profile in forwarded messages",
  calls: "Who can call me",
  peer_to_peer: "Peer-to-peer calls",
  group_invites: "Group and channel invitations",
  bio: "Bio",
  birthday: "Birthday",
};
const audience: Record<PrivacyValue, MessageKey> = {
  everybody: "Everybody", contacts: "My contacts", nobody: "Nobody",
};
const reset = (event: CoreChange) => event.kind === "reset" || event.kind === "storageUnavailable";
type PrivacyClient = CoreClient & Pick<CoreOperations, "getAccountPrivacy" | "setAccountPrivacy">;
type TwoFactorClient = CoreClient & Pick<CoreOperations, "getAccountTwoFactor" | "setAccountTwoFactor">;

function hasPrivacy(client: CoreClient): client is PrivacyClient {
  return typeof client.getAccountPrivacy === "function" && typeof client.setAccountPrivacy === "function";
}
function hasTwoFactor(client: CoreClient): client is TwoFactorClient {
  return typeof client.getAccountTwoFactor === "function" && typeof client.setAccountTwoFactor === "function";
}
export function hasAccountControls(client: CoreClient, plugin: PluginSummary) {
  return !!plugin.capabilities?.privacy && hasPrivacy(client) || !!plugin.capabilities?.two_factor && hasTwoFactor(client);
}

export function privacyAvailable(account: AccountSummary, plugin: PluginSummary) {
  return account.enabled && account.phase === "running" && account.state === "connected"
    && !account.reconnecting && plugin.phase === "running";
}

export function AccountPrivacyPanel({client, account, plugin, close, available}: {
  client: CoreClient; account: AccountSummary; plugin: PluginSummary; close: () => void; available: boolean;
}) {
  const { t } = useLocale();
  const privacy = !!plugin.capabilities?.privacy;
  const twoFactor = !!plugin.capabilities?.two_factor;
  return <AccountDialog title={t("Privacy and security")} subtitle={account.label || plugin.name} close={close}>
    {!available && <p role="status">{t("Account controls are unavailable.")}</p>}
    {available && privacy && hasPrivacy(client) && <PrivacyFields client={client} accountId={account.accountId} telegram={plugin.pluginId === "telegram"}/>}
    {available && twoFactor && hasTwoFactor(client) && <TwoFactorFields client={client} accountId={account.accountId}/>}
  </AccountDialog>;
}

function PrivacyFields({client, accountId, telegram}: {client: PrivacyClient; accountId: string; telegram: boolean}) {
  const { t } = useLocale();
  const read = useCallback(() => client.getAccountPrivacy({accountId}), [client, accountId]);
  const { data, error, retry } = useSnapshot(client, read, reset);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const [selected, setSelected] = useState<{key: string; value: PrivacyValue} | null>(null);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false), live = useRef(false);
  useLayoutEffect(() => {
    live.current = true;
    return () => { live.current = false; };
  }, []);
  const rule = data?.rules.find(item => item.key === selected?.key);
  async function save(event: FormEvent) {
    event.preventDefault();
    if (!selected || !rule || !rule.choices.includes(selected.value) || selected.value === rule.value || pending.current || error) return;
    pending.current = true;
    setBusy(true);
    setNotice(null);
    setSelected(null);
    try {
      await client.setAccountPrivacy({accountId, ...selected});
      if (live.current) setNotice("Privacy setting saved.");
    } catch (cause) {
      if (live.current) setNotice(uncertain(cause) ? "The setting may have changed. Check its current value." : "Could not save this privacy setting.");
    } finally {
      pending.current = false;
      if (live.current) { setBusy(false); retry(); }
    }
  }
  return <form onSubmit={save}>
    <h3>{t("Privacy")}</h3>
    {telegram && <p>{t("Manage privacy exceptions in Telegram.")}</p>}
    {error ? <p role="alert" className="account-error">{t("Could not read privacy settings.")}</p>
      : !data ? <p role="status">{t("Reading privacy settings…")}</p>
      : !data.rules.length && <p>{t("No privacy settings are available here.")}</p>}
    <fieldset disabled={busy || error}>
      {!error && data?.rules.map(item => <label key={item.key} className="account-field">
        {telegram && Object.hasOwn(labels, item.key) ? t(labels[item.key]) : item.label}
        <select value={selected?.key === item.key ? selected.value : item.value} disabled={item.choices.length === 1}
          onChange={event => {
            const value = item.choices.find(choice => choice === event.currentTarget.value);
            setSelected(value && value !== item.value ? {key:item.key, value} : null);
          }}>
          {item.choices.map(value => <option key={value} value={value}>{t(audience[value])}</option>)}
        </select>
      </label>)}
    </fieldset>
    {notice && <p role="status">{t(notice)}</p>}
    <div className="account-auth-actions">
      <button type="button" disabled={busy} onClick={() => {setSelected(null); retry();}}>{t("Refresh")}</button>
      <button className="account-primary" disabled={busy || error || !selected || !rule || selected.value === rule.value}>{t("Save privacy setting")}</button>
    </div>
  </form>;
}

function uncertain(cause: unknown) {
  return cause !== null && typeof cause === "object" && "outcomeUnknown" in cause && cause.outcomeUnknown === true;
}

function readField(fields: FormData, key: string) {
  const value = fields.get(key);
  return typeof value === "string" && value ? value : null;
}

function TwoFactorFields({client, accountId}: {client: TwoFactorClient; accountId: string}) {
  const { t, renderNotice } = useLocale();
  const [editing, setEditing] = useState<"password" | "remove" | null>(null);
  const [busy, setBusy] = useState(false);
  const [submitted, setSubmitted] = useState<string | null>(null);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  const pending = useRef(false), live = useRef(false);
  const read = useCallback(() => client.getAccountTwoFactor({accountId}), [client, accountId]);
  const { data, error, retry } = useSnapshot(client, read, reset);
  const readStep = useCallback(() => busy ? client.getAuthStep({accountId}) : Promise.resolve(null), [client, accountId, busy]);
  const relevantStep = useCallback((event: CoreChange) => reset(event) || event.kind === "account" && event.accountId === accountId, [accountId]);
  const { data: step, error: stepError } = useSnapshot(client, readStep, relevantStep);
  const challenge = busy && step?.flow === "two_factor" && step.kind === "email_code" ? step : null;
  useLayoutEffect(() => {
    live.current = true;
    return () => { live.current = false; };
  }, []);
  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!data || error || !editing || pending.current) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const newPassword = readField(fields, "newPassword");
    if (editing === "password" && (newPassword === null || newPassword !== readField(fields, "confirmation"))) {
      setNotice("Enter matching new passwords.");
      return;
    }
    const params = {
      accountId, currentPassword: readField(fields, "currentPassword"), newPassword,
      hint: readField(fields, "hint"), email: readField(fields, "email"),
    };
    form.reset();
    pending.current = true;
    setBusy(true);
    setSubmitted(null);
    setNotice(null);
    try {
      await client.setAccountTwoFactor(params);
      if (live.current) setNotice("Two-step verification updated.");
    } catch (cause) {
      if (live.current) setNotice(uncertain(cause) ? "Check the current two-step verification settings." : "Could not update two-step verification.");
    } finally {
      pending.current = false;
      if (live.current) { setBusy(false); setEditing(null); retry(); }
    }
  }
  async function submitCode(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!challenge || submitted === challenge.stepId) return;
    const code = readField(new FormData(event.currentTarget), "code");
    event.currentTarget.reset();
    if (code === null) return;
    setSubmitted(challenge.stepId);
    try {
      await client.submitAuth({accountId, flow: challenge.flow, stepId: challenge.stepId, value: code});
    } catch {
      if (live.current) {setSubmitted(null); setNotice("Could not send the confirmation code.");}
    }
  }
  async function cancelCode() {
    if (!challenge) return;
    try { await client.cancelAuth({accountId, flow: challenge.flow}); }
    catch { if (live.current) setNotice("Could not cancel confirmation."); }
  }
  function edit(value: typeof editing) { setEditing(value); setNotice(null); }
  return <section>
    <h3>{t("Two-step verification")}</h3>
    {error ? <p role="alert" className="account-error">{t("Could not read two-step verification settings.")}</p>
      : !data ? <p role="status">{t("Reading two-step verification settings…")}</p>
      : <>
        <p>{t(data.enabled ? "Two-step verification is on." : "Two-step verification is off.")}</p>
        {data.enabled && data.hint && <p dir="auto">{t("Password hint")} · {data.hint}</p>}
        {data.enabled && data.hasRecoveryEmail !== null && <p>{t(data.hasRecoveryEmail ? "Recovery email is configured." : "Recovery email is missing.")}</p>}
        {data.limit && <p>{t(data.limit === "passport" ? "Manage your password in Telegram to preserve Telegram Passport data."
          : data.limit === "pendingEmail" ? "Finish the pending recovery email confirmation in Telegram."
          : "Manage this password in Telegram.")}</p>}
      </>}
    {!editing && <div className="account-auth-actions">
      <button type="button" disabled={busy} onClick={retry}>{t("Refresh")}</button>
      {data && !data.limit && !error && <>
        <button type="button" onClick={() => edit("password")}>{t(data.enabled ? "Change password" : "Set password")}</button>
        {data.enabled && <button type="button" onClick={() => edit("remove")}>{t("Remove password")}</button>}
      </>}
    </div>}
    {editing && data && !data.limit && !error && !busy && <form onSubmit={save} autoComplete="off">
      {editing === "remove" && <p>{t("Removing the password turns off two-step verification.")}</p>}
      {data.enabled && <label className="account-field">{t("Current password")}<input name="currentPassword" type="password" autoComplete="off" required maxLength={1024}/></label>}
      {editing === "password" && <>
        <label className="account-field">{t("New password")}<input name="newPassword" type="password" autoComplete="off" required maxLength={1024}/></label>
        <label className="account-field">{t("Confirm new password")}<input name="confirmation" type="password" autoComplete="off" required maxLength={1024}/></label>
        <label className="account-field">{t("Password hint (optional)")}<input name="hint" maxLength={1024}/></label>
        <label className="account-field">{t("Recovery email (optional)")}<input name="email" type="email" autoComplete="off" maxLength={320}/></label>
      </>}
      <div className="account-auth-actions"><button type="button" onClick={() => edit(null)}>{t("Cancel")}</button>
        <button className="account-primary">{t(editing === "remove" ? "Confirm password removal" : "Save password")}</button></div>
    </form>}
    {busy && !challenge && <p role="status">{t(stepError ? "Could not read the confirmation step." : "Waiting for two-step verification…")}</p>}
    {challenge && <form key={challenge.stepId} onSubmit={submitCode} autoComplete="off">
      <h4>{t("Confirm recovery email")}</h4>
      {challenge.error && <p className="account-error" role="alert">{renderNotice(challenge.error)}</p>}
      <label className="account-field">{t("Email code")}<input name="code" type="text" inputMode="numeric" autoComplete="off" required
        minLength={challenge.minLength ?? undefined} maxLength={challenge.maxLength ?? undefined} pattern="[0-9]+" disabled={submitted === challenge.stepId}/></label>
      <div className="account-auth-actions"><button type="button" disabled={submitted === challenge.stepId} onClick={() => void cancelCode()}>{t("Cancel")}</button>
        <button className="account-primary" disabled={submitted === challenge.stepId}>{t("Continue")}</button></div>
    </form>}
    {notice && <p role="status">{t(notice)}</p>}
  </section>;
}
