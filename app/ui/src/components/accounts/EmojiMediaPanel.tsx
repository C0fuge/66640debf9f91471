import { useChatAppearance } from "../../preferences/PreferencesProvider";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AccountSummary, CoreClient, PluginSummary } from "../../core";
import { emojiSupported, validEmojiPack, validEmojiPacks, validEmojiSymbol, type EmojiPackList, type EmojiPackView, type EmojiSource } from "../../core/emojiMedia";
import { disposeMediaResource, emojiAnimationMime, readCachedAnimation } from "../../core/mediaSource";
import { useLocale } from "../../i18n";
import { AccountDialog } from "./AccountDialog";
import { cachedMediaWork } from "../thread/cachedMedia";
import { cachedMediaPlayer } from "../thread/cachedMediaPlayer";
import "./stickers.css";

export function emojiMediaAvailable(account: AccountSummary | null | undefined, plugin: PluginSummary | null | undefined) {
  return account?.enabled === true && account.pluginId === plugin?.pluginId && account.phase === "running"
    && account.state === "connected" && !account.reconnecting && plugin.phase === "running";
}

function Animation({data, label, failed}: {data:unknown; label:string; failed:()=>void}) {
  const host = useRef<HTMLDivElement>(null);
  const allowMotion = useChatAppearance().animationDuration > 0;
  const onFailure = useRef(failed);
  onFailure.current = failed;
  useLayoutEffect(() => {
    let active = true;
    let destroy: (() => void) | null = null;
    const container = host.current;
    if (!container) return;
    void import("lottie-web/build/player/lottie_light_canvas").then(({default: lottie}) => {
      if (!active) return;
      const preference = window.matchMedia("(prefers-reduced-motion: reduce)");
      const player = lottie.loadAnimation({container, renderer:"canvas", animationData:data,
        loop:allowMotion, autoplay:allowMotion && !preference.matches});
      const updateMotion = () => { if (allowMotion && !preference.matches) player.play(); else player.pause(); };
      preference.addEventListener("change", updateMotion);
      destroy = () => { preference.removeEventListener("change", updateMotion); player.destroy(); };
      player.addEventListener("data_failed", () => onFailure.current());
      player.addEventListener("error", () => onFailure.current());
    }).catch(() => { if (active) onFailure.current(); });
    return () => {active = false; destroy?.();};
  }, [data, allowMotion]);
  return <div ref={host} className="emoji-animation" role="img" aria-label={label}/>;
}

export function EmojiPreview({client, accountId, source, label, available, close}: {
  client:CoreClient; accountId:string; source:EmojiSource; label:string;
  available:boolean; close?:()=>void;
}) {
  const {t} = useLocale();
  const work = useMemo(() => cachedMediaWork(client), [client]);
  const [media, setMedia] = useState<Awaited<ReturnType<typeof work.open>>>(null);
  const [vector, setVector] = useState<unknown>(null);
  const [failure, setFailure] = useState(false);
  const [revoked, setRevoked] = useState(false);
  const mediaUrl = useRef<string|null>(null);
  const player = useMemo(() => cachedMediaPlayer(() => mediaUrl.current), []);
  const sourceKey = JSON.stringify(source);

  useLayoutEffect(() => {
    if (!available) return;
    setMedia(null); setVector(null); setFailure(false); setRevoked(false);
    let active = true, settled = false;
    let unwatch: (()=>void) | undefined;
    let release: (()=>Promise<void>) | undefined;
    let opened: Awaited<ReturnType<typeof work.open>>;
    function invalidate() {
      if (!active) return;
      active = false;
      unwatch?.();
      player.clear();
      mediaUrl.current = null;
      disposeMediaResource(opened?.resource);
      if (release) void release();
      setMedia(null);
      setVector(null);
      setRevoked(true);
    }
    const current = () => active;
    const selection = JSON.parse(sourceKey) as EmojiSource;
    void (async () => {
      const stop = await client.subscribe(change => {
        if (change.kind === "reset" || change.kind === "storageUnavailable" || change.kind === "inventory"
          || change.kind === "account" && change.accountId === accountId
          || selection.kind === "message" && (change.kind === "chatInvalidated" || change.kind === "historyClear")
            && change.accountId === accountId && change.chatId === selection.thread.chatId) invalidate();
      });
      if (!current()) { stop(); return; }
      unwatch = stop;
      opened = await work.open({purpose:"emoji", accountId, source:selection}, current, closeSession => {release = closeSession;});
      if (!current() || !opened) return;
      if (opened.descriptor.kind === "animation") {
        const data = await readCachedAnimation(opened.resource, emojiAnimationMime);
        if (!current()) return;
        setVector(data);
      }
      settled = true;
      mediaUrl.current = opened.resource.url;
      setMedia(opened);
    })().catch(() => {
      if (current()) setFailure(true);
      if (!settled) {
        player.clear();
      mediaUrl.current = null;
      disposeMediaResource(opened?.resource);
        if (release) void release();
      }
    });
    return () => {
      active = false;
      unwatch?.();
      player.clear();
      mediaUrl.current = null;
      disposeMediaResource(opened?.resource);
      if (release) void release();
    };
  }, [accountId, available, client, player, sourceKey, work]);
  function failed() {
    player.clear();
    disposeMediaResource(media?.resource);
    if (media) void media.close();
    setFailure(true);
  }
  return <section className="sticker-static-preview sticker-video-preview" aria-label={t("Emoji preview")}>
    {!available || revoked || failure ? <p role="status">{t("This emoji could not be displayed.")}</p>
      : !media ? <p role="status">{t("Opening emoji…")}</p>
      : media.descriptor.kind === "animation" ? <Animation data={vector} label={label} failed={failed}/>
      : media.descriptor.kind === "video" ? <video ref={player.retain} controls loop muted playsInline preload="metadata" aria-label={label} onError={failed}/>
      : <img ref={player.retain} alt={label} onError={failed}/>}
    {close && <button type="button" onClick={close}>{t("Close preview")}</button>}
  </section>;
}

export function EmojiPacksPanel({client, account, plugin, available, close}: {
  client:CoreClient; account:AccountSummary; plugin:PluginSummary; available:boolean; close:()=>void;
}) {
  const { t, formatNumber } = useLocale();
  const [catalog, setCatalog] = useState<EmojiPackList | null>(null);
  const [pack, setPack] = useState<EmojiPackView | null>(null);
  const [preview, setPreview] = useState<{source:EmojiSource;label:string} | null>(null);
  const [value, setValue] = useState("");
  const [watching, setWatching] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const original = useRef({active:false, epoch:0, busy:false});
  const accountId = account.accountId;
  const hasPacks = emojiSupported(plugin, "custom_emoji") && !!client.listEmojiPacks && !!client.openEmojiPack;
  const hasAnimated = emojiSupported(plugin, "emoji.animated") && !!client.openEmojiMedia && !!client.cachedMediaSource;
  useLayoutEffect(() => {
    if (!available) return;
    let active = true;
    let unwatch: (()=>void) | undefined;
    const state = original.current;
    setWatching(false);
    void client.subscribe(change => {
      if (change.kind === "reset" || change.kind === "inventory" || change.kind === "storageUnavailable"
        || change.kind === "account" && change.accountId === accountId) {
        ++state.epoch;
        setCatalog(null); setPack(null); setPreview(null);
      }
    }).then(stop => {
      if (!active) {stop(); return;}
      unwatch = stop;
      state.active = true;
      setWatching(true);
    }).catch(() => {if (active) setError(true);});
    return () => {active = false; state.active = false; ++state.epoch; unwatch?.();};
  }, [accountId, available, client]);

  async function load(packId?: string) {
    const state = original.current;
    if (!available || !state.active || state.busy || !client.openEmojiPack || !client.listEmojiPacks) return;
    const epoch = ++state.epoch;
    state.busy = true;
    setBusy(true); setError(false); setPack(null); setPreview(null);
    if (!packId) setCatalog(null);
    const current = () => state.active && state.epoch === epoch;
    try {
      if (packId && catalog) {
        const result = await client.openEmojiPack({accountId, context:catalog.context, packId});
        if (!validEmojiPack(result, packId)) throw Error();
        if (current()) setPack(result);
      } else {
        const result = await client.listEmojiPacks({accountId});
        if (!validEmojiPacks(result)) throw Error();
        if (current()) setCatalog(result);
      }
    } catch {if (current()) setError(true);}
    finally {
      state.busy = false;
      if (state.active) setBusy(false);
    }
  }

  return <AccountDialog title={t("Telegram emoji")} close={close}>
    {!available && <p role="status">{t("Telegram emoji are unavailable for this account.")}</p>}
    {error && <p role="status">{t("Could not load Telegram emoji.")}</p>}
    {hasPacks && <button type="button" disabled={!available || !watching || busy} onClick={() => void load()}>{t("Load custom emoji packs")}</button>}
    {busy && <p role="status">{t("Loading emoji…")}</p>}
    {hasAnimated && <form className="media-catalog-search" onSubmit={event => {
      event.preventDefault();
      if (available && watching && validEmojiSymbol(value.trim())) {
        setPreview({source:{kind:"animated", emoji:value.trim()}, label:value.trim()});
      }
    }}>
      <label>{t("Standard emoji")}<input value={value} maxLength={128} onChange={event => setValue(event.target.value)} disabled={!available}/></label>
      <button type="submit" disabled={!available || !watching || !validEmojiSymbol(value.trim())}>{t("Preview animated emoji")}</button>
    </form>}
    {preview && <EmojiPreview key={JSON.stringify(preview.source)} client={client} accountId={accountId}
      source={preview.source} label={preview.label} available={available && watching} close={() => setPreview(null)}/>}
    {available && catalog && <ul className="sticker-choice-list" aria-label={t("Custom emoji packs")}>
      {catalog.packs.map(item => <li key={item.id}>
        <button type="button" disabled={!watching || busy} onClick={() => void load(item.id)} dir="auto">{item.title}</button>
        <span>{formatNumber(item.count)}</span>
      </li>)}
      {!catalog.packs.length && <li>{t("No installed custom emoji packs.")}</li>}
    </ul>}
    {available && pack && <section>
      <h3 dir="auto">{pack.pack.title}</h3>
      <ul className="emoji-pack-items" aria-label={t("Custom emoji")}>
        {pack.items.map(item => <li key={item.id}>
          <button type="button" disabled={!watching || !client.openEmojiMedia || !client.cachedMediaSource}
            onClick={() => setPreview({source:{kind:"pack", context:pack.context, emojiId:item.id}, label:item.emoji})}>{item.emoji}</button>
        </li>)}
      </ul>
      {!pack.items.length && <p>{t("No supported custom emoji in this pack.")}</p>}
    </section>}
  </AccountDialog>;
}
