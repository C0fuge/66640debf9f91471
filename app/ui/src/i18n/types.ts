export type Locale = "en" | "ru";
export type MessageCatalog = Record<string, { en: string; ru: string }>;
export type MessageParams = Record<string, string | number>;
