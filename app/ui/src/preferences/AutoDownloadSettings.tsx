import { useId, type ReactNode } from "react";
import { useLocale } from "../i18n";
import { autoDownloadChatKinds, autoDownloadMediaKinds, defaultAutoDownloadPreferences,
  maximumAutoDownloadMiB, validAutoDownloadLimit, type AutoDownloadPreferences } from "./model";
import { settingAnchor } from "./settingsSearch";

const chatLabels = { privateChats: "Private chats", groups: "Groups", channels: "Channels" } as const;
const mediaLabels = { photos: "Photos", videos: "Videos", files: "Files", audio: "Voice messages and music" } as const;

export function AutoDownloadSettings({ value = defaultAutoDownloadPreferences, disabled, edit, children }: {
  value?: AutoDownloadPreferences;
  disabled: boolean;
  edit: (limits: AutoDownloadPreferences) => void;
  children?: ReactNode;
}) {
  const { t } = useLocale();
  const id = useId();
  const heading = `${id}-heading`;
  const description = `${id}-description`;
  return <fieldset className="preferences-notifications preferences-auto-download" disabled={disabled}>
    <legend>{t("Data and storage")}</legend>
    {children}
    <section className="preferences-auto-download-rules" {...settingAnchor("auto-download")}>
      <h3 id={heading}>{t("Automatic media download")}</h3>
      <p id={description}>{t("Limits are in MiB (0–4000). Set a limit to 0 to turn off automatic downloads. Automatic downloads are capped at 2048 MiB per file.")}</p>
      <table aria-labelledby={heading}>
        <thead><tr>
          <th scope="col">{t("Media type")}</th>
          {autoDownloadChatKinds.map(chat => <th key={chat} scope="col" id={`${id}-${chat}`}>{t(chatLabels[chat])}</th>)}
        </tr></thead>
        <tbody>{autoDownloadMediaKinds.map(media => <tr key={media}>
          <th scope="row" id={`${id}-${media}`}>{t(mediaLabels[media])}</th>
          {autoDownloadChatKinds.map(chat => <td key={chat}>
            <input type="number" inputMode="numeric" min={0} max={maximumAutoDownloadMiB} step={1}
              aria-labelledby={`${id}-${chat} ${id}-${media}`} aria-describedby={description}
              value={value[chat][media]} onChange={event => {
                const { value: text, valueAsNumber, validity } = event.currentTarget;
                const limit = text === "" && !validity.badInput ? 0 : valueAsNumber;
                if (validAutoDownloadLimit(limit)) edit({ ...value, [chat]: { ...value[chat], [media]: limit } });
              }}/>
          </td>)}
        </tr>)}</tbody>
      </table>
    </section>
  </fieldset>;
}
