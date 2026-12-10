import type { ReactNode } from "react";
import { useLocale } from "../i18n";
import { useStreamerMode } from "./PreferencesProvider";

/** Leave the original text out of the DOM while a screen is shared. */
export function MessagePreview({ children }: { children: ReactNode }) {
  const masked = useStreamerMode();
  const { t } = useLocale();
  return masked ? <span className="streamer-mask">{t("Message hidden")}</span> : children;
}
