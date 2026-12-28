import { AppLockButton, useAppLockConfigured } from "../components/AppLock";
import { lockSupport } from "../core/appLock";
import { indexedCacheBackupAvailable, profileArchiveAvailable } from "../core/databaseBackup";
import { NotificationExceptionsDialog } from "../components/notifications/NotificationExceptionsDialog";
import { SettingsSearch } from "./SettingsSearch";
import { settingAnchor, type SettingTarget } from "./settingsSearch";
import { AppearanceFields } from "./AppearanceFields";
import { AutoDownloadSettings } from "./AutoDownloadSettings";
import { CacheSettings } from "./CacheSettings";
import { DownloadDestinationSettings } from "./DownloadDestinationSettings";
import { DatabaseBackupSettings } from "./DatabaseBackupSettings";
import { defaultChatAppearance } from "./appearance";
import type { CoreClient } from "../core";
import { GhostModeControl, hasGhostMode } from "./GhostModeControl";
import { useCallback,useId,useLayoutEffect,useRef,useState,type ReactNode } from "react";
import { localeSelectionReady,useLocale } from "../i18n";
import { useAppPreferences } from "./PreferencesProvider";
import { themeTokens } from "./theme";
import { accentNames,accentPresets,isThemeId,namedPaletteIds,namedPalettes,paletteAccent,resolvePalette } from "./palettes";
import type { CoreChange } from "../core";
import { useSnapshot } from "../components/useSnapshot";
import { RelationshipCategoriesDialog } from "../components/relationships/RelationshipCategoriesDialog";
import { defaultNotificationChatKinds, defaultQuietHours, defaultTrayPreferences, validNotificationTime, type NotificationPreferences, type TrayPreferences } from "./model";
import "./preferences.css";
const windowSettings = [
  ["closeToTray", "close-to-tray", "Keep running in the tray when closed"],
  ["startHidden", "start-hidden", "Start hidden in the tray"],
  ["escapeToTray", "escape-to-tray", "Escape minimises to the tray"],
] as const;
const badgeSettings = [
  ["unreadBadge", "tray-badge", "Unread count on the tray icon"],
  ["countMuted", "badge-count-muted", "Count muted chats"],
] as const;
const trayTargets = [...windowSettings, ...badgeSettings].map(([, target]) => target);
const inventoryChanged=(change:CoreChange)=>change.kind==="inventory"||change.kind==="account"||change.kind==="reset";
export function AppSettings({client}: {client?: CoreClient} = {}){const {state}=useAppPreferences();return state.open?<PreferencesDialog client={client}/>:null;}
function PreferencesDialog({client}: {client?: CoreClient}){
  const {store,state,system}=useAppPreferences(),{t,renderNotice}=useLocale();const dialog=useRef<HTMLDialogElement>(null),heading=useId();
  const trayAvailable = !!client?.escapeToTray;
  const passcodeAvailable = !!client && lockSupport(client) === "complete";
  const appLockConfigured = useAppLockConfigured();
  const preferences=state.draft,defaults=themeTokens({...preferences,incomingBubble:null,outgoingBubble:null},system);
  const palette = resolvePalette(preferences.theme, system);
  const suggestions=accentPresets(palette),selectedAccent=suggestions.indexOf(preferences.accent);
  const [categoriesOpen, setCategoriesOpen] = useState(false);
  const categoryOpener = useRef<HTMLButtonElement>(null);
  const [exceptionsOpen, setExceptionsOpen] = useState(false);
  const exceptionsOpener = useRef<HTMLButtonElement>(null);
  const exceptionsAvailable = !!(client?.listChatNotificationExceptions && client.getChatNotificationMode && client.setChatNotificationMode);
  const ghostAvailable = hasGhostMode(client);
  const categoryAvailable = !!(client?.listRelationshipCategories && client.saveRelationshipCategories);
  const unavailable: SettingTarget[] = [];
  const cacheAvailable = !!(client?.getCacheUsage && client.clearMediaCache);
  const downloadDestinationAvailable = !!(client?.getDownloadDestination && client.clearDownloadFolder && client.setAskDownloadPath);
  const databaseBackupAvailable = !!(client?.createDatabaseBackup && client.restoreDatabaseBackup);
  const profileBackupAvailable = databaseBackupAvailable && profileArchiveAvailable(client);
  if (!cacheAvailable) unavailable.push("storage-cache", "cache-limit");
  if (!downloadDestinationAvailable) unavailable.push("download-folder", "ask-download-path");
  if (!databaseBackupAvailable) unavailable.push("database-backup");
  if (!profileBackupAvailable && (!databaseBackupAvailable || !indexedCacheBackupAvailable(client))) unavailable.push("indexed-cache-backup");
  if (!profileBackupAvailable) unavailable.push("profile-archive-sessions", "profile-archive-credentials");
  if (!profileBackupAvailable || !appLockConfigured) unavailable.push("profile-archive-app-lock");
  if (!localeSelectionReady) unavailable.push("language");
  if (!categoryAvailable) unavailable.push("relationships");
  if (!exceptionsAvailable) unavailable.push("notification-exceptions");
  if (!ghostAvailable) unavailable.push("ghost");
  if (!trayAvailable) unavailable.push(...trayTargets);
  if (!passcodeAvailable) unavailable.push("app-passcode");
  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    element.querySelector<HTMLElement>('[data-setting="theme"] select')?.focus({ preventScroll: true });
    return () => element.close();
  }, []);
  function jumpToSetting(setting: SettingTarget) {
    const anchor = dialog.current?.querySelector<HTMLElement>(`[data-setting="${setting}"]`);
    if (!anchor) return;
    const target = anchor.querySelector<HTMLElement>("input:enabled, select:enabled, button:enabled") ?? anchor;
    target.focus({ preventScroll: true });
    anchor.scrollIntoView({ block: "center", inline: "nearest" });
  }
  return <><dialog ref={dialog} className="preferences-dialog" aria-labelledby={heading} onCancel={event=>{event.preventDefault();store.cancel();}}>
    <h2 id={heading}>{t("App settings")}</h2>
    <div className="preferences-body">
    <p>{t("Appearance changes are previewed live and stored when you press Save.")}</p>
    <SettingsSearch unavailable={unavailable} disabled={state.saving} jump={jumpToSetting}/>
    <fieldset disabled={state.saving}>
      <label {...settingAnchor("theme")}>{t("Theme")}<select aria-label={t("Theme")} value={preferences.theme} onChange={event=>{if(isThemeId(event.target.value))store.edit({theme:event.target.value});}}>
        <option value="system">{t("Follow system theme")}</option>
        <optgroup label={t("Classic palettes")}><option value="dark">{t("Classic dark")}</option><option value="light">{t("Classic light")}</option></optgroup>
        {(["light","dark"] as const).map(mode=><optgroup key={mode} label={t(mode==="light"?"Light palettes":"Dark palettes")}>
          {namedPaletteIds.filter(id=>namedPalettes[id].mode===mode).map(id=><option key={id} value={id}>{t(namedPalettes[id].label)}</option>)}
        </optgroup>)}</select></label>
      <div className="preferences-presets" role="group" aria-label={t("Accent suggestions")}>
        {suggestions.map((colour,index)=><button key={colour} type="button" className="preferences-swatch" aria-pressed={preferences.accent===colour}
          onClick={()=>store.edit({accent:colour})}><span aria-hidden="true" style={{backgroundColor:colour}}/>{t(accentNames[index])}</button>)}
      </div>
      <p className="preferences-accent-selection" role="status">{t("Selected accent")}: {selectedAccent<0?t("Custom"):t(accentNames[selectedAccent])}</p>
      <label className="preferences-colour" {...settingAnchor("accent")}>{t("Accent colour")}<input type="color" aria-label={t("Accent colour")} value={preferences.accent} onChange={event=>store.edit({accent:event.target.value.toLowerCase()})}/><span>{preferences.accent}</span></label>
      <button type="button" className="preferences-palette-accent" data-setting="palette-accent" onClick={()=>store.edit({accent:paletteAccent(palette)})}>{t("Use palette accent")}</button>
      <label className="preferences-colour" {...settingAnchor("incoming-bubble")}>{t("Incoming bubble")}<input type="color" aria-label={t("Incoming bubble")} value={preferences.incomingBubble??defaults["bubble-in"]}
        onChange={event=>store.edit({incomingBubble:event.target.value.toLowerCase()})}/><span>{preferences.incomingBubble??defaults["bubble-in"]}</span></label>
      <label className="preferences-check"><input type="checkbox" aria-label={t("Use default incoming bubble")} checked={preferences.incomingBubble===null}
        onChange={event=>store.edit({incomingBubble:event.target.checked?null:defaults["bubble-in"]})}/>{t("Use theme default")}</label>
      <label className="preferences-colour" {...settingAnchor("outgoing-bubble")}>{t("Outgoing bubble")}<input type="color" aria-label={t("Outgoing bubble")} value={preferences.outgoingBubble??defaults["bubble-out"]}
        onChange={event=>store.edit({outgoingBubble:event.target.value.toLowerCase()})}/><span>{preferences.outgoingBubble??defaults["bubble-out"]}</span></label>
      <label className="preferences-check"><input type="checkbox" aria-label={t("Use default outgoing bubble")} checked={preferences.outgoingBubble===null}
        onChange={event=>store.edit({outgoingBubble:event.target.checked?null:defaults["bubble-out"]})}/>{t("Use theme default")}</label>
      <AppearanceFields value={preferences.appearance ?? defaultChatAppearance} edit={appearance => store.edit({appearance})}/>
      {localeSelectionReady&&<label {...settingAnchor("language")}>{t("Language")}<select aria-label={t("Language")} value={preferences.locale} onChange={event=>store.edit({locale:event.target.value as "en"|"ru"})}>
        <option value="en">{t("English")}</option><option value="ru">{t("Русский")}</option></select></label>}
      <label className="preferences-check" {...settingAnchor("streamer")}><input type="checkbox" checked={preferences.streamerMode===true}
        onChange={event=>store.edit({streamerMode:event.target.checked})}/>{t("Streamer mode")}</label>
      <label className="preferences-check" {...settingAnchor("send-keys")}><input type="checkbox" checked={preferences.sendWithCtrlEnter===true}
        onChange={event=>store.edit({sendWithCtrlEnter:event.target.checked})}/>{t("Send messages with Ctrl+Enter")}</label>
      {categoryAvailable && <button className="preferences-palette-accent" type="button" data-setting="relationships"
        ref={categoryOpener} aria-haspopup="dialog" onClick={() => setCategoriesOpen(true)}>{t("Manage relationship categories")}</button>}
      {trayAvailable && <TraySettings legend="Window" controls={windowSettings}/>}
      <NotificationSettings>
        {exceptionsAvailable && <button type="button" className="preferences-palette-accent" data-setting="notification-exceptions"
          ref={exceptionsOpener} aria-haspopup="dialog" onClick={() => setExceptionsOpen(true)}>{t("Notification exceptions")}</button>}
      </NotificationSettings>
      {trayAvailable && <TraySettings legend="Unread badge" controls={badgeSettings}/>}
    </fieldset>
    <AutoDownloadSettings value={preferences.autoDownload} disabled={state.saving} edit={autoDownload => store.edit({ autoDownload })}>
      {cacheAvailable && client && <CacheSettings client={client} limit={preferences.mediaCacheMiB} edit={mediaCacheMiB => store.edit({ mediaCacheMiB })}/>}
      {downloadDestinationAvailable && client && <DownloadDestinationSettings client={client}/>}
      {databaseBackupAvailable && client && <DatabaseBackupSettings client={client} appLockConfigured={appLockConfigured}/>}
    </AutoDownloadSettings>
    <fieldset className="preferences-notifications" disabled={state.saving}>
      <legend>{t("Privacy")}</legend>
      {passcodeAvailable && <AppLockButton inPreferences/>}
      <label className="preferences-check" {...settingAnchor("mark-read-on-open")}>
        <input type="checkbox" checked={preferences.markReadOnOpen === true}
          onChange={event => store.edit({ markReadOnOpen: event.target.checked })}/>
        {t("Mark chats read when opened")}
      </label>
      <p>{t("Marks unread messages that are visible when you open or return to a supported chat, and while new messages arrive. Ghost mode keeps them unread.")}</p>
      <label className="preferences-check" {...settingAnchor("track-last-seen")}>
        <input type="checkbox" checked={preferences.trackLastSeen === true}
          onChange={event => store.edit({ trackLastSeen: event.target.checked })}/>
        {t("Track last seen locally")}
      </label>
      <p>{t("Save activity the app already sees on this computer.")}</p>
    </fieldset>
    {ghostAvailable && <GhostModeControl client={client}/>}
    </div>
    <footer className="preferences-footer">
    {state.notice&&<p className="preferences-notice" role="status">{renderNotice(state.notice)}</p>}
    {state.baseRevision==="18446744073709551615"&&<p role="status">{t("Preferences revision is exhausted. Save is disabled.")}</p>}
    <div className="preferences-actions"><button type="button" disabled={state.saving} onClick={store.defaults}>{t("Restore defaults")}</button>
      <button type="button" disabled={!state.watching||state.reading||state.saving} onClick={store.reread}>{t("Reread latest")}</button>
      <button type="button" disabled={state.saving} onClick={store.cancel}>{t("Cancel")}</button>
      <button className="preferences-save" type="button" disabled={!store.canSave()} onClick={()=>void store.save()}>{t(state.saving?"Saving…":"Save preferences")}</button></div>
    </footer>
  </dialog>
  {categoriesOpen && client && <RelationshipCategoriesDialog client={client} close={() => {
    setCategoriesOpen(false);
    queueMicrotask(() => categoryOpener.current?.focus());
  }}/>}
  {exceptionsOpen && client && <NotificationExceptionsDialog client={client} close={() => {
    setExceptionsOpen(false);
    queueMicrotask(() => exceptionsOpener.current?.focus());
  }}/>}</>;
}

function TraySettings({ legend, controls }: {
  legend: "Window" | "Unread badge";
  controls: typeof windowSettings | typeof badgeSettings;
}) {
  const { store, state } = useAppPreferences();
  const { t } = useLocale();
  const tray = state.draft.tray ?? defaultTrayPreferences;
  const edit = (key: keyof TrayPreferences, checked: boolean) => store.edit({ tray: { ...tray, [key]: checked } });
  return <section className="preferences-notifications" aria-label={t(legend)}>
    <h3>{t(legend)}</h3>
    {controls.map(([key, target, label]) => <label key={key} className="preferences-check" {...settingAnchor(target)}>
      <input type="checkbox" checked={tray[key]} disabled={key === "countMuted" && !tray.unreadBadge}
        onChange={event => edit(key, event.target.checked)}/>{t(label)}
    </label>)}
  </section>;
}

function NotificationSettings({ children }: { children?: ReactNode }){
  const {client,store,state}=useAppPreferences(),{locale,t}=useLocale();
  const read=useCallback(()=>client.inventory({}),[client]);
  const {data:inventory,error,retry}=useSnapshot(client,read,inventoryChanged);
  const settings=state.draft.notifications;
  const quietHours=settings.quietHours??defaultQuietHours;
  const chatKinds=settings.chatKinds??defaultNotificationChatKinds;
  const kindControls = [
    ["privateChats", "notify-private-chats", "Notify for private chats"],
    ["groups", "notify-groups", "Notify for groups"],
    ["channels", "notify-channels", "Notify for channels"],
  ] as const;
  const text=(en:string,ru:string)=>locale==="ru"?ru:en;
  const edit=(change:Partial<NotificationPreferences>)=>store.edit({notifications:{...settings,...change}});
  return <section className="preferences-notifications" aria-labelledby="notification-settings-heading">
    <h3 id="notification-settings-heading" {...settingAnchor("notifications")}>{t("Desktop notifications")}</h3>
    <label className="preferences-check" {...settingAnchor("notifications-enabled")}><input type="checkbox" checked={settings.enabled} onChange={event=>edit({enabled:event.target.checked})}/>{t("Enable notifications")}</label>
    {kindControls.map(([kind, target, label]) => <label key={kind} className="preferences-check" {...settingAnchor(target)}>
      <input type="checkbox" checked={chatKinds[kind]} disabled={!settings.enabled}
        onChange={event=>edit({chatKinds:{...chatKinds,[kind]:event.target.checked}})}/>{t(label)}
    </label>)}
    <label className="preferences-check" {...settingAnchor("reaction-notifications")}><input type="checkbox" checked={settings.reactions} disabled={!settings.enabled} onChange={event=>edit({reactions:event.target.checked})}/>{t("Reaction notifications")}</label>
    <label className="preferences-check" {...settingAnchor("notification-sound")}><input type="checkbox" checked={settings.sound} disabled={!settings.enabled} onChange={event=>edit({sound:event.target.checked})}/>{t("Notification sound")}</label>
    <label className="preferences-check" {...settingAnchor("muted-notifications")}><input type="checkbox" checked={settings.mentionMuted??false} disabled={!settings.enabled}
      onChange={event=>edit({mentionMuted:event.target.checked})}/>{t("Notify about mentions and replies in muted chats")}</label>
    <label className="preferences-check" {...settingAnchor("quiet-hours")}><input type="checkbox" checked={quietHours.enabled} disabled={!settings.enabled}
      onChange={event=>edit({quietHours:{...quietHours,enabled:event.target.checked}})}/>{t("Quiet hours")}</label>
    <p>{t("Mute notification sounds during quiet hours. Times are local.")}</p>
    <div className="preferences-quiet-times">
      <label {...settingAnchor("quiet-start")}>{t("Quiet hours start")}<input type="time" value={quietHours.start} disabled={!settings.enabled||!quietHours.enabled}
        onChange={event=>{const start=event.target.value;if(validNotificationTime(start))edit({quietHours:{...quietHours,start}});}}/></label>
      <label {...settingAnchor("quiet-end")}>{t("Quiet hours end")}<input type="time" value={quietHours.end} disabled={!settings.enabled||!quietHours.enabled}
        onChange={event=>{const end=event.target.value;if(validNotificationTime(end))edit({quietHours:{...quietHours,end}});}}/></label>
    </div>
    <h4 {...settingAnchor("notify-accounts")}>{t("Notify for accounts")}</h4>
    {error?<p role="status">{text("Could not load accounts.","Не удалось загрузить аккаунты.")} <button type="button" onClick={retry}>{text("Retry","Повторить")}</button></p>
      :!inventory?<p role="status">{text("Loading accounts…","Загрузка аккаунтов…")}</p>
      :inventory.accounts.length===0?<p>{text("No accounts yet.","Аккаунтов пока нет.")}</p>
      :inventory.accounts.map((account,index)=>{
        const included=!settings.excludedAccounts.includes(account.accountId);
        const platform=inventory.plugins.find(plugin=>plugin.pluginId===account.pluginId)?.name??text("Account","Аккаунт");
        const label=account.label?.trim()||`${platform} ${index+1}`;
        return <label className="preferences-check" key={account.accountId}><input type="checkbox" checked={included}
          disabled={!settings.enabled||(included&&settings.excludedAccounts.length>=64)} onChange={event=>edit({excludedAccounts:event.target.checked
            ?settings.excludedAccounts.filter(id=>id!==account.accountId):[...settings.excludedAccounts,account.accountId]})}/><span>{label}{account.label?.trim()?` · ${platform}`:""}</span></label>;
      })}
    {settings.excludedAccounts.length>=64&&<p role="status">{text("The limit is 64 excluded accounts. Enable an account to exclude another.","Можно исключить до 64 аккаунтов. Включите один аккаунт, чтобы исключить другой.")}</p>}
    {children}
  </section>;
}
