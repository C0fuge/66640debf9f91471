import { settingAnchor } from "./settingsSearch";
import { useLocale, type MessageKey } from "../i18n";
import { appearanceRanges, avatarShapes, chatBackgrounds, type ChatAppearance } from "./appearance";

const shapeLabels: Record<ChatAppearance["avatarShape"], MessageKey> = {
  classic: "Classic", circle: "Circle", rounded: "Rounded square", square: "Square",
};
const backgroundLabels: Record<ChatAppearance["chatBackground"], MessageKey> = {
  plain: "Plain", dots: "Dots", grid: "Grid",
};
const sliders = [
  {field:"bubbleRadius", label:"Bubble corner radius", unit:"{value} px"},
  {field:"messageTextSize", label:"Message text size", unit:"{value} px"},
  {field:"bubbleWidth", label:"Maximum bubble width", unit:"{value}%"},
  {field:"animationDuration", label:"UI animation duration", unit:"{value} ms"},
] as const;

export function AppearanceFields({value, edit}: {value: ChatAppearance; edit: (appearance: ChatAppearance) => void}) {
  const { t, formatNumber } = useLocale();
  return <fieldset className="preferences-chat-appearance">
    <legend {...settingAnchor("chat-appearance")}>{t("Chat appearance")}</legend>
    <label {...settingAnchor("avatar-shape")}>{t("Avatar shape")}
      <select value={value.avatarShape} onChange={event => {
        const avatarShape = avatarShapes.find(shape => shape === event.currentTarget.value);
        if (avatarShape) edit({...value, avatarShape});
      }}>
        {avatarShapes.map(shape => <option key={shape} value={shape}>{t(shapeLabels[shape])}</option>)}
      </select>
    </label>
    {sliders.map(({field, label, unit}) => <label key={field} className="preferences-range" {...settingAnchor(field)}>
      <span>{t(label)}</span>
      <input type="range" aria-label={t(label)} {...appearanceRanges[field]} value={value[field]}
        onChange={event => edit({...value, [field]:event.currentTarget.valueAsNumber})}/>
      <output>{t(unit, {value:formatNumber(value[field])})}</output>
    </label>)}
    <label {...settingAnchor("chat-background")}>{t("Chat background")}
      <select value={value.chatBackground} onChange={event => {
        const chatBackground = chatBackgrounds.find(background => background === event.currentTarget.value);
        if (chatBackground) edit({...value, chatBackground});
      }}>
        {chatBackgrounds.map(background => <option key={background} value={background}>{t(backgroundLabels[background])}</option>)}
      </select>
    </label>
    <label className="preferences-check" {...settingAnchor("compact-list")}><input type="checkbox" checked={value.compactChatList}
      onChange={event => edit({...value, compactChatList:event.currentTarget.checked})}/>{t("Compact chat list")}</label>
  </fieldset>;
}
