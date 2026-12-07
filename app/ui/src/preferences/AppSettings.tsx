import { useId,useLayoutEffect,useRef } from "react";
import { localeSelectionReady,useLocale } from "../i18n";
import { useAppPreferences } from "./PreferencesProvider";
import { themeTokens } from "./theme";
import { accentNames,accentPresets,isThemeId,namedPaletteIds,namedPalettes,paletteAccent,resolvePalette } from "./palettes";
import "./preferences.css";
export function AppSettings(){const {state}=useAppPreferences();return state.open?<PreferencesDialog/>:null;}
function PreferencesDialog(){
  const {store,state,system}=useAppPreferences(),{t,renderNotice}=useLocale();const dialog=useRef<HTMLDialogElement>(null),heading=useId();
  const preferences=state.draft,defaults=themeTokens({...preferences,incomingBubble:null,outgoingBubble:null},system);
  const palette = resolvePalette(preferences.theme, system);
  const suggestions=accentPresets(palette),selectedAccent=suggestions.indexOf(preferences.accent);
  useLayoutEffect(()=>{const element=dialog.current!;element.showModal();return()=>element.close();},[]);
  return <dialog ref={dialog} className="preferences-dialog" aria-labelledby={heading} onCancel={event=>{event.preventDefault();store.cancel();}}>
    <h2 id={heading}>{t("App settings")}</h2><p>{t("Live preview. Changes are saved only when you press Save.")}</p>
    <fieldset disabled={state.saving}>
      <label>{t("Theme")}<select aria-label={t("Theme")} value={preferences.theme} onChange={event=>{if(isThemeId(event.target.value))store.edit({theme:event.target.value});}}>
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
      <label className="preferences-colour">{t("Accent colour")}<input type="color" aria-label={t("Accent colour")} value={preferences.accent} onChange={event=>store.edit({accent:event.target.value.toLowerCase()})}/><span>{preferences.accent}</span></label>
      <button type="button" className="preferences-palette-accent" onClick={()=>store.edit({accent:paletteAccent(palette)})}>{t("Use palette accent")}</button>
      <label className="preferences-colour">{t("Incoming bubble")}<input type="color" aria-label={t("Incoming bubble")} value={preferences.incomingBubble??defaults["bubble-in"]}
        onChange={event=>store.edit({incomingBubble:event.target.value.toLowerCase()})}/><span>{preferences.incomingBubble??defaults["bubble-in"]}</span></label>
      <label className="preferences-check"><input type="checkbox" aria-label={t("Use default incoming bubble")} checked={preferences.incomingBubble===null}
        onChange={event=>store.edit({incomingBubble:event.target.checked?null:defaults["bubble-in"]})}/>{t("Use theme default")}</label>
      <label className="preferences-colour">{t("Outgoing bubble")}<input type="color" aria-label={t("Outgoing bubble")} value={preferences.outgoingBubble??defaults["bubble-out"]}
        onChange={event=>store.edit({outgoingBubble:event.target.value.toLowerCase()})}/><span>{preferences.outgoingBubble??defaults["bubble-out"]}</span></label>
      <label className="preferences-check"><input type="checkbox" aria-label={t("Use default outgoing bubble")} checked={preferences.outgoingBubble===null}
        onChange={event=>store.edit({outgoingBubble:event.target.checked?null:defaults["bubble-out"]})}/>{t("Use theme default")}</label>
      {localeSelectionReady&&<label>{t("Language")}<select aria-label={t("Language")} value={preferences.locale} onChange={event=>store.edit({locale:event.target.value as "en"|"ru"})}>
        <option value="en">{t("English")}</option><option value="ru">{t("Русский")}</option></select></label>}
    </fieldset>
    {state.notice&&<p className="preferences-notice" role="status">{renderNotice(state.notice)}</p>}
    {state.baseRevision==="18446744073709551615"&&<p role="status">{t("Preferences revision is exhausted. Save is disabled.")}</p>}
    <div className="preferences-actions"><button type="button" disabled={state.saving} onClick={store.defaults}>{t("Restore defaults")}</button>
      <button type="button" disabled={!state.watching||state.reading||state.saving} onClick={store.reread}>{t("Reread latest")}</button>
      <button type="button" disabled={state.saving} onClick={store.cancel}>{t("Cancel")}</button>
      <button className="preferences-save" type="button" disabled={!store.canSave()} onClick={()=>void store.save()}>{t(state.saving?"Saving…":"Save preferences")}</button></div>
  </dialog>;
}
