import { useLayoutEffect, useSyncExternalStore } from "react";
import { LocateFixed, SkipBack, SkipForward, X } from "lucide-react";
import { useLocale } from "../../i18n";
import { useStreamerMode } from "../../preferences/PreferencesProvider";
import type { persistentAudio } from "./persistentAudio";
import "./persistent-audio.css";

export function PersistentAudioBar({ player, show }: { player: ReturnType<typeof persistentAudio>; show: () => void }) {
  const { t, renderNotice } = useLocale();
  const masked = useStreamerMode();
  const { track } = useSyncExternalStore(player.subscribe, player.snapshot);
  const audio = track?.element;
  const audioLabel = t("Saved audio");
  useLayoutEffect(() => { audio?.setAttribute("aria-label", audioLabel); }, [audio, audioLabel]);
  useLayoutEffect(() => {
    if (audio) audio.focus();
  }, [audio]);
  return <section className="persistent-audio" aria-label={t("Audio player")} hidden={!track}>
    <div className="persistent-audio-controls">
      <button type="button" aria-label={t("Previous track")} title={t("Previous track")} disabled={!track?.previous}
        onClick={event => { if (event.nativeEvent.isTrusted) void player.move(-1); }}><SkipBack size={17} aria-hidden="true" /></button>
      <button type="button" aria-label={t("Next track")} title={t("Next track")} disabled={!track?.next}
        onClick={event => { if (event.nativeEvent.isTrusted) void player.move(1); }}><SkipForward size={17} aria-hidden="true" /></button>
    </div>
    <div className="persistent-audio-track">
      <strong dir="auto" title={masked ? undefined : track?.name ?? undefined}>{masked ? t("Saved audio") : track?.name || t("Saved audio")}</strong>
      {!masked && track?.title && <span dir="auto" title={track.title}>{track.title}</span>}
    </div>
    <div className="persistent-audio-host" ref={player.attach} hidden={!track?.loaded} />
    <div className="persistent-audio-controls">
      <button type="button" aria-label={t("Show in chat")} title={t("Show in chat")} disabled={!track?.show}
        onClick={event => { if (event.nativeEvent.isTrusted) show(); }}><LocateFixed size={17} aria-hidden="true" /></button>
      <button type="button" aria-label={t("Close player")} title={t("Close player")} onClick={player.close}><X size={19} aria-hidden="true" /></button>
    </div>
    {(track?.notice || track?.busy) && <span role="status" className="persistent-audio-status">{track.notice ? renderNotice(track.notice) : t("Opening saved attachment…")}</span>}
  </section>;
}
