import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { CachedMediaSource, CoreClient, ThreadKey } from "../core";
import { validChatThumbnailDescriptor, type ChatThumbnail as Thumbnail } from "../core/chatThumbnails";
import { cachedMediaToken, disposeMediaResource, validMediaResource } from "../core/mediaSource";

type Job = () => Promise<void>;
type Lane = { jobs: Set<Job>; busy: boolean; timer?: number };
const thumbnailLanes = new WeakMap<CoreClient, Lane>();

function schedule(lane: Lane) {
  if (lane.busy || lane.timer !== undefined || !lane.jobs.size) return;
  lane.timer = window.setTimeout(() => {
    lane.timer = undefined;
    const job = lane.jobs.values().next().value;
    if (!job) return;
    lane.jobs.delete(job);
    lane.busy = true;
    void job().finally(() => { lane.busy = false; schedule(lane); });
  }, 40);
}

function queue(client: CoreClient, job: Job) {
  let lane = thumbnailLanes.get(client);
  if (!lane) { lane = { jobs: new Set(), busy: false }; thumbnailLanes.set(client, lane); }
  const current = lane;
  current.jobs.add(job);
  schedule(current);
  return () => {
    current.jobs.delete(job);
    if (!current.jobs.size && current.timer !== undefined) {
      window.clearTimeout(current.timer);
      current.timer = undefined;
    }
  };
}

function rowVisible(row: HTMLElement, root: HTMLElement) {
  const box = row.getBoundingClientRect();
  const bounds = root.getBoundingClientRect();
  return row.isConnected && document.visibilityState === "visible"
    && Math.min(box.right, bounds.right, innerWidth) > Math.max(box.left, bounds.left, 0)
    && Math.min(box.bottom, bounds.bottom, innerHeight) > Math.max(box.top, bounds.top, 0);
}

type PaintResult = "ready" | "failed" | "retired";
type Paint = { url: string; ready: boolean; finish: (result: PaintResult) => void };

export function ChatThumbnail({ client, thread, thumbnail, scroller, current, placement = "list" }: {
  client: CoreClient; thread: ThreadKey; thumbnail: Thumbnail;
  scroller: RefObject<HTMLDivElement | null>; current: () => boolean;
  placement?: "list" | "history";
}) {
  const [image, setImage] = useState<Paint | null>(null);
  const position = useRef<HTMLSpanElement>(null);
  const guard = useRef(current);
  useLayoutEffect(() => { guard.current = current; }, [current]);
  const { accountId, chatId } = thread;
  const { messageId, rowKey, revision, kind } = thumbnail;

  useLayoutEffect(() => {
    const row = position.current?.closest<HTMLElement>(placement === "history" ? ".thread-bubble" : ".chat-row");
    const viewport = scroller.current;
    const { openChatThumbnail, cachedMediaSource, closeCachedMedia } = client;
    if (!row || !viewport || !openChatThumbnail || !cachedMediaSource || !closeCachedMedia || typeof IntersectionObserver !== "function") return;

    let mounted = true;
    let terminal = false;
    let cancelQueued: (() => void) | null = null;
    let stopCurrent: ((dispose?: boolean) => void) | null = null;
    const sameScope = () => mounted && guard.current();
    const visible = () => rowVisible(row, viewport);

    async function read() {
      cancelQueued = null;
      if (!sameScope() || !visible()) return;

      let interrupted = false;
      let finishPaint: Paint["finish"] | undefined;
      let resource: CachedMediaSource | undefined;
      let sessionId: string | undefined;
      let closing: Promise<unknown> | undefined;
      function release() {
        disposeMediaResource(resource);
        resource = undefined;
        if (sessionId && !closing) closing = client.closeCachedMedia({ sessionId }).catch(() => undefined);
        return closing;
      }
      function canPublish() {
        if (!sameScope()) terminal = true;
        return !terminal && !interrupted && visible();
      }
      stopCurrent = (dispose = false) => {
        interrupted = true;
        finishPaint?.("retired");
        if (dispose) void release();
      };

      try {
        const descriptor = await openChatThumbnail!.call(client, {
          thread: { accountId, chatId, topicId: null }, thumbnail: { messageId, rowKey, revision, kind },
        });
        if (cachedMediaToken(descriptor?.sessionId)) sessionId = descriptor.sessionId;
        if (!validChatThumbnailDescriptor(descriptor)) { terminal = true; return; }
        if (!canPublish()) return;
        resource = await cachedMediaSource!.call(client, descriptor);
        if (!validMediaResource(resource, descriptor)) { terminal = true; return; }
        if (!canPublish()) return;

        const url = resource.url;
        let timer = 0;
        const result = await new Promise<PaintResult>(resolve => {
          finishPaint = resolve;
          timer = window.setTimeout(() => resolve("failed"), 10000);
          setImage({ url, ready: false, finish: resolve });
        });
        window.clearTimeout(timer);
        finishPaint = undefined;
        const ready = result === "ready" && canPublish();
        terminal ||= ready || result === "failed";
        if (mounted) setImage(value => ready && sameScope() && value ? { ...value, ready: true } : null);
      } catch {
        // A missing or unreadable local thumbnail keeps the original text preview.
        terminal = true;
      } finally {
        await release();
        stopCurrent = null;
        // A return to view may have happened while the original still owned the lane.
        visibility();
      }
    }

    function visibility() {
      if (!sameScope()) terminal = true;
      if (!terminal && visible()) {
        if (!stopCurrent && !cancelQueued) cancelQueued = queue(client, read);
      } else {
        cancelQueued?.();
        cancelQueued = null;
        stopCurrent?.();
      }
    }

    // Only actually visible rows may admit an open. Virtual overscan is not visibility.
    const observer = new IntersectionObserver(visibility, { root: viewport });
    observer.observe(row);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      mounted = false;
      observer.disconnect();
      document.removeEventListener("visibilitychange", visibility);
      cancelQueued?.();
      stopCurrent?.(true);
    };
  }, [client, scroller, accountId, chatId, messageId, rowKey, revision, kind, placement]);

  const playable = kind === "video" || kind === "gif" || kind === "video_note";
  return <span ref={position} className={placement === "history" ? "history-media-preview" : "chat-mini-preview"} data-ready={image?.ready === true}
    data-kind={kind} data-round={kind === "video_note"} aria-hidden="true">
    {image && <img src={image.url} alt="" draggable={false} onLoad={() => image.finish("ready")} onError={() => image.finish("failed")} />}
    {image?.ready && playable && <span className="chat-mini-play" />}
  </span>;
}
