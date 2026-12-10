import { useId, useRef, useState } from "react";
import { Search, X } from "lucide-react";
import { useLocale } from "../i18n";
import { searchSettings, type SettingTarget } from "./settingsSearch";

export function SettingsSearch({ unavailable, disabled, jump }: {
  unavailable: readonly SettingTarget[]; disabled: boolean; jump: (target: SettingTarget) => void;
}) {
  const { locale, t } = useLocale();
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const firstResult = useRef<HTMLButtonElement>(null);
  const [query, setQuery] = useState("");
  const matches = searchSettings(query, locale, unavailable);
  return <div className="settings-search">
    <div className="settings-search-input">
      <Search size={16} aria-hidden="true"/>
      <input ref={input} type="search" aria-label={t("Search settings")} placeholder={t("Search settings")}
        aria-controls={matches.length ? id : undefined} value={query} disabled={disabled}
        onChange={event => setQuery(event.target.value)} onKeyDown={event => {
          if (!matches.length || event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
          if (event.key === "Enter") { event.preventDefault(); jump(matches[0].target); }
          if (event.key === "ArrowDown") { event.preventDefault(); firstResult.current?.focus(); }
        }}/>
      {query && <button type="button" aria-label={t("Clear search")} disabled={disabled}
        onClick={() => { setQuery(""); input.current?.focus(); }}><X size={16} aria-hidden="true"/></button>}
    </div>
    {matches.length > 0 ? <ul id={id} role="list" aria-label={t("Matching settings")}>
      {matches.map(({ target, label }, index) => <li key={target}>
        <button ref={index === 0 ? firstResult : undefined} type="button" aria-label={t("Go to {setting}", { setting: label })}
          disabled={disabled} onClick={() => jump(target)}>{label}</button>
      </li>)}
    </ul> : query.trim() && <p role="status">{t("No matching settings.")}</p>}
  </div>;
}
