import { useEffect, useRef, useState } from "react";
import type { CachedMediaSource, CoreClient, ThreadKey } from "../../core";
import { disposeMediaResource, validMediaResource, validStickerThumbnail } from "../../core/mediaSource";

export function ChatAvatar({ client, thread, available, initials }: {
  client: CoreClient; thread: ThreadKey; available: boolean; initials: string;
}) {
  const [url, setUrl] = useState<string | null>(null);
  const settle = useRef<() => void>(() => {});
  const {accountId, chatId} = thread;
  useEffect(() => {
    setUrl(null);
    if (!available || !client.openChatAvatar || !client.cachedMediaSource) return;
    let active = true;
    let source: CachedMediaSource | undefined;
    let sessionId: string | undefined;
    const release = () => {
      disposeMediaResource(source);
      if (sessionId) void client.closeCachedMedia({sessionId}).catch(() => undefined);
      sessionId = undefined;
    };
    settle.current = release;
    void (async () => {
      try {
        const descriptor = await client.openChatAvatar!({thread: {accountId, chatId, topicId: null}});
        if (!validStickerThumbnail(descriptor)) return;
        sessionId = descriptor.sessionId;
        if (!active) { release(); return; }
        source = await client.cachedMediaSource!(descriptor);
        if (!active || !validMediaResource(source, descriptor)) { release(); return; }
        setUrl(source.url);
      } catch {
        release();
      }
    })();
    return () => { active = false; release(); };
  }, [client, accountId, chatId, available]);
  return <span className="thread-avatar" aria-hidden="true">
    {url && available
      ? <img alt="" src={url} onLoad={() => settle.current()} onError={() => {settle.current(); setUrl(null);}} />
      : initials || "#"}
  </span>;
}
