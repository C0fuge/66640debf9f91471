import { translate, type Locale, type MessageKey } from "../i18n";
import { namedPaletteIds, namedPalettes } from "./palettes";

interface SettingEntry {
  label: MessageKey;
  keywords?: Record<Locale, string>;
  aliases?: readonly MessageKey[];
}

const settings = {
  theme: { label: "Theme", keywords: { en: "appearance colors colours palette dark light", ru: "оформление цвета палитра темная светлая" },
    aliases: ["Follow system theme", "Classic dark", "Classic light", ...namedPaletteIds.map(id => namedPalettes[id].label)] },
  accent: { label: "Accent colour", keywords: { en: "accent color colours highlight", ru: "цвета акцент подсветка" } },
  "palette-accent": { label: "Use palette accent" },
  "incoming-bubble": { label: "Incoming bubble", keywords: { en: "message bubble color colour", ru: "цвет входящих пузырь сообщения" } },
  "outgoing-bubble": { label: "Outgoing bubble", keywords: { en: "message bubble color colour", ru: "цвет исходящих пузырь сообщения" } },
  "chat-appearance": { label: "Chat appearance", keywords: { en: "layout display", ru: "оформление вид интерфейс" } },
  "avatar-shape": { label: "Avatar shape" },
  bubbleRadius: { label: "Bubble corner radius" },
  messageTextSize: { label: "Message text size", keywords: { en: "font zoom", ru: "шрифт масштаб" } },
  bubbleWidth: { label: "Maximum bubble width" },
  animationDuration: { label: "UI animation duration", keywords: { en: "motion", ru: "движение" } },
  "chat-background": { label: "Chat background", keywords: { en: "wallpaper", ru: "обои" } },
  "compact-list": { label: "Compact chat list", keywords: { en: "density", ru: "плотность" } },
  language: { label: "Language", aliases: ["English", "Русский"] },
  streamer: { label: "Streamer mode", keywords: { en: "privacy hide previews screen sharing", ru: "приватность скрыть сообщения демонстрация экрана" } },
  "send-keys": { label: "Send messages with Ctrl+Enter", keywords: { en: "keyboard shortcut send keys return", ru: "клавиатура отправка клавиши сочетание" } },
  relationships: { label: "Manage relationship categories", keywords: { en: "contacts tags people labels", ru: "контакты метки категории отношений" } },
  "close-to-tray": { label: "Keep running in the tray when closed", keywords: {
    en: "window quit minimize minimise", ru: "окно закрытие сворачивание выход трей",
  } },
  "start-hidden": { label: "Start hidden in the tray", keywords: {
    en: "window startup minimize minimise", ru: "окно запуск сворачивание трей",
  } },
  "escape-to-tray": { label: "Escape minimises to the tray", keywords: {
    en: "window keyboard shortcut minimize", ru: "окно клавиша сворачивание трей",
  } },
  "tray-badge": { label: "Unread count on the tray icon", aliases: ["Unread badge"] },
  "badge-count-muted": { label: "Count muted chats", aliases: ["Unread badge"] },
  notifications: { label: "Desktop notifications", keywords: { en: "alerts", ru: "оповещения" } },
  "notifications-enabled": { label: "Enable notifications" },
  "notify-private-chats": { label: "Notify for private chats" },
  "notify-groups": { label: "Notify for groups" },
  "notify-channels": { label: "Notify for channels" },
  "notification-exceptions": { label: "Notification exceptions", keywords: {
    en: "per chat always never notify", ru: "исключения отдельные чаты всегда никогда уведомления",
  } },
  "reaction-notifications": { label: "Reaction notifications" },
  "notification-sound": { label: "Notification sound", keywords: { en: "audio mute", ru: "звук громкость" } },
  "muted-notifications": { label: "Notify about mentions and replies in muted chats" },
  "quiet-hours": { label: "Quiet hours", keywords: { en: "do not disturb mute schedule", ru: "не беспокоить расписание тишина" } },
  "quiet-start": { label: "Quiet hours start", aliases: ["Quiet hours"] },
  "quiet-end": { label: "Quiet hours end", aliases: ["Quiet hours"] },
  "notify-accounts": { label: "Notify for accounts" },
  "storage-cache": { label: "Storage usage", aliases: ["Thumbnails", "Downloaded media", "Profile photos"],
    keywords: { en: "clear folder cache", ru: "кэш очистить папка" } },
  "cache-limit": { label: "Download cache limit (MiB)", keywords: { en: "size", ru: "размер" } },
  "download-folder": { label: "Download folder", aliases: ["Choose download folder", "Clear download folder"],
    keywords: { en: "save files destination directory", ru: "сохранять файл каталог место загрузки" } },
  "ask-download-path": { label: "Ask where to save each file", keywords: { en: "prompt for download location", ru: "спрашивать папка путь загрузки" } },
  "database-backup": { label: "Database backup", aliases: ["Create database backup", "Restore database backup"],
    keywords: { en: "snapshot database restore recovery profile", ru: "снимок копия резервирование восстановление профиль база данных" } },
  "indexed-cache-backup": { label: "Include indexed media cache", aliases: ["Create backup archive", "Choose backup archive and destination"],
    keywords: { en: "downloaded files snapshot media thumbnails avatars", ru: "архив копия загруженные файлы кэш миниатюры аватары" } },
  "profile-archive-sessions": { label: "Include account sessions", aliases: ["Create profile archive"],
    keywords: { en: "backup archive restore session transfer", ru: "резервная копия архив восстановить перенос сеанс" } },
  "profile-archive-credentials": { label: "Include saved sign-in credentials", aliases: ["Restore archive with sign-in data or App Lock…"],
    keywords: { en: "backup archive keyring restore", ru: "резервная копия архив восстановить хранилище ключей" } },
  "profile-archive-app-lock": { label: "Include App Lock passcode verifier",
    keywords: { en: "backup archive restore passcode app lock pin", ru: "резервная копия архив восстановить пароль блокировка" } },
  "auto-download": { label: "Automatic media download", keywords: {
    en: "auto download auto-download autodownload downloads limit size", ru: "автозагрузка загрузка скачивание хранение автоматически лимит размер",
  }, aliases: ["Data and storage", "Private chats", "Groups", "Channels", "Photos", "Videos", "Files", "Voice messages and music"] },
  "app-passcode": { label: "Passcode", keywords: { en: "privacy lock manual idle", ru: "приватность пароль блокировка бездействие" }, aliases: ["Only when I lock it"] },
  "mark-read-on-open": { label: "Mark chats read when opened", keywords: {
    en: "privacy automatic read receipts opening conversations unread", ru: "приватность автоматически при открытии чата уведомления о прочтении",
  } },
  "track-last-seen": { label: "Track last seen locally", keywords: {
    en: "privacy activity history", ru: "приватность история активности",
  } },
  ghost: { label: "Ghost mode", keywords: { en: "privacy invisible read receipts typing", ru: "приватность невидимка статус прочтения набор текста" } },
} satisfies Record<string, SettingEntry>;

export type SettingTarget = keyof typeof settings;
const settingTargets = Object.keys(settings) as SettingTarget[];
const normalized = (text: string) => text.normalize("NFKC").toLowerCase().replace(/ё/g, "е").replace(/\s+/gu, " ").trim();

export function searchSettings(query: string, locale: Locale, unavailable: readonly SettingTarget[]) {
  const needle = normalized(query);
  if (!needle) return [];
  const terms = needle.split(" ");
  return settingTargets.flatMap(target => {
    if (unavailable.includes(target)) return [];
    const entry: SettingEntry = settings[target];
    const label = translate(locale, entry.label);
    const title = normalized(label);
    const searchText = normalized([label, entry.keywords?.[locale], ...(entry.aliases ?? []).map(key => translate(locale, key))].join(" "));
    if (!terms.every(term => searchText.includes(term))) return [];
    const rank = title === needle ? 0 : terms.every(term => title.includes(term)) ? 1 : 2;
    return [{ target, label, rank }];
  }).sort((a, b) => a.rank - b.rank);
}

export const settingAnchor = (target: SettingTarget) => ({ "data-setting": target, tabIndex: -1 });
