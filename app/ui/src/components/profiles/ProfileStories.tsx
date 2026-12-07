import { useEffect, useRef, useState } from "react";
import type { CachedMediaSource, CoreClient, ProfileStoriesView } from "../../core";
import { disposeMediaResource, validCachedMedia, validMediaResource } from "../../core/mediaSource";
import { useLocale } from "../../i18n";
import { failureText } from "../thread/shared";

type Props = {
  client: CoreClient;
  accountId: string;
  userId: string;
  context: string;
  current: () => boolean;
};

function validStories(result: ProfileStoriesView, accountId: string, userId: string) {
  if (result?.accountId !== accountId || result.userId !== userId
      || !Array.isArray(result.items) || result.items.length > 128) return false;
  const ids = new Set<string>();
  const utf8 = new TextEncoder();
  return result.items.every(item => {
    if (!item || typeof item.storyId !== "string" || !/^[1-9]\d{0,9}$/.test(item.storyId)
        || ids.has(item.storyId) || (item.kind !== "photo" && item.kind !== "video")
        || !(item.caption === null || typeof item.caption === "string" && utf8.encode(item.caption).length <= 32768)
        || !Number.isSafeInteger(item.postedAt) || !Number.isSafeInteger(item.expiresAt)
        || item.expiresAt <= item.postedAt || item.expiresAt > 8.64e15 || item.postedAt < -8.64e15) return false;
    ids.add(item.storyId);
    return true;
  });
}

export function ProfileStories({ client, accountId, userId, context, current }: Props) {
  const { t, renderNotice, formatDate } = useLocale();
  const active = useRef(false);
  const reading = useRef(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [result, setResult] = useState<ProfileStoriesView | null>(null);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);
  useEffect(() => {
    if (!result) return;
    const expires = result.items.reduce((earliest, item) =>
      item.expiresAt > now ? Math.min(earliest, item.expiresAt) : earliest, Infinity);
    if (!Number.isFinite(expires)) return;
    const timeout = setTimeout(() => setNow(Date.now()), Math.min(2_147_483_647, Math.max(1, expires - Date.now())));
    return () => clearTimeout(timeout);
  }, [result, now]);

  async function load() {
    if (reading.current || !client.listProfileStories || !current()) return;
    reading.current = true;
    setBusy(true);
    setResult(null);
    setNotice("");
    try {
      const answer = await client.listProfileStories({ accountId, userContext: context });
      if (!active.current || !current()) return;
      if (!validStories(answer, accountId, userId)) throw {code: "internal"};
      setNow(Date.now());
      setResult(answer);
    } catch (error) {
      if (active.current && current()) setNotice(failureText(error));
    } finally {
      reading.current = false;
      if (active.current) setBusy(false);
    }
  }

  const items = result?.items.filter(item => item.expiresAt > now);
  const [selected, setSelected] = useState<string | null>(null);
  return <section className="profile-actions">
    <button type="button" disabled={busy} onClick={() => {setSelected(null); void load();}}>{t("List active stories")}</button>
    {busy && <p role="status">{t("Loading active stories…")}</p>}
    {notice && <p role="status">{renderNotice(notice)}</p>}
    {items?.length === 0 && <p role="status">{t("No supported active stories.")}</p>}
    {!!items?.length && <ul>{items.map(item => <li key={item.storyId}>
      <strong>{t(item.kind === "photo" ? "Photo story" : "Video story")}</strong>{" "}
      <time dateTime={new Date(item.postedAt).toISOString()}>
        {formatDate(new Date(item.postedAt), {dateStyle: "medium", timeStyle: "short"})}
      </time>
      {item.caption && <p dir="auto">{item.caption}</p>}
      {client.openProfileStory && client.cachedMediaSource && (selected===item.storyId
        ? <StoryPreview client={client} accountId={accountId} userId={userId} context={context}
            current={current} item={item} close={() => setSelected(null)} />
        : <button type="button" onClick={() => setSelected(item.storyId)}>{t("View story")}</button>)}
    </li>)}</ul>}
  </section>;
}

function StoryPreview({ client, accountId, context, current, item, close }: Props & {
  item: ProfileStoriesView["items"][number]; close: () => void;
}) {
  const { t, renderNotice } = useLocale();
  const [url, setUrl] = useState<string | null>(null);
  const [notice, setNotice] = useState("");
  const admission = useRef(current);
  admission.current = current;
  const release = useRef<() => void>(() => {});
  const {storyId, kind} = item;
  useEffect(() => {
    const open = client.openProfileStory, sourceFor = client.cachedMediaSource;
    if (!open || !sourceFor || !admission.current()) return;
    let active = true;
    let source: CachedMediaSource | undefined;
    let sessionId: string | undefined;
    function dispose() {
      disposeMediaResource(source);
      if (sessionId) void client.closeCachedMedia({sessionId}).catch(() => undefined);
      sessionId = undefined;
    }
    release.current = dispose;
    void (async () => {
      try {
        const descriptor = await open({accountId,userContext:context,storyId});
        if (!validCachedMedia(descriptor)) throw {code:"unsupported"};
        sessionId = descriptor.sessionId;
        if (!active || !admission.current()) { dispose(); return; }
        if (descriptor.kind !== (kind === "photo" ? "image" : "video")) throw {code:"unsupported"};
        source = await sourceFor(descriptor);
        if (!active || !admission.current()) { dispose(); return; }
        if (!validMediaResource(source,descriptor)) throw {code:"unsupported"};
        setUrl(source.url);
      } catch (error) {
        dispose();
        if (active && admission.current()) setNotice(failureText(error));
      }
    })();
    return () => {active = false; dispose();};
  }, [client,accountId,context,storyId,kind]);

  function failed() {
    release.current();
    setUrl(null);
    setNotice("Story media unavailable.");
  }
  return <div className="profile-story-preview">
    {notice ? <p role="status">{renderNotice(notice)}</p> : url
      ? kind === "photo"
        ? <img src={url} alt={t("Photo story")} onError={failed}/>
        : <video src={url} controls preload="metadata" aria-label={t("Video story")} onError={failed}/>
      : <p role="status">{t("Loading story…")}</p>}
    <button type="button" onClick={close}>{t("Close story")}</button>
  </div>;
}
