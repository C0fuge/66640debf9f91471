import type { CoreChange, CoreClient, HistoryPage, Inventory } from "../../core";
import type { GlobalDestination } from "../globalSearch";
import { cachedMediaMessage, cachedMediaMoveObserved, cachedMediaObserved, cachedMediaScopeInvalidated, type CachedMediaTarget, type cachedMediaView } from "./cachedMedia";
import { cachedMediaPlayer } from "./cachedMediaPlayer";
import { validCachedHistory } from "./cachedSearch";
import { validTopic } from "./topics";

type View = ReturnType<typeof cachedMediaView>;
type Track = {
  view: View;
  element: HTMLAudioElement;
  gallery: readonly CachedMediaTarget[];
  title: string;
  topicId: string | null;
  generation: string | null;
  runtime: string;
  player: ReturnType<typeof cachedMediaPlayer>;
  unsubscribe: () => void;
  revision: number;
  validating: boolean;
  action: "move" | "show" | null;
};

function runtime(inventory: Inventory | null, id: string) {
  const account = inventory?.accounts.find(row => row.accountId === id);
  const plugin = inventory?.plugins.find(row => row.pluginId === account?.pluginId);
  return account && plugin ? JSON.stringify([account.pluginId, account.enabled, account.phase, account.state, account.reconnecting, plugin.phase]) : null;
}

export function persistentAudio(client: CoreClient) {
  let track: Track | null = null;
  let host: HTMLDivElement | null = null;
  let watching = false;
  let inventory: Inventory | null = null;
  const listeners = new Set<() => void>();

  function neighbor(active: Track, step: -1 | 1) {
    const index = active.gallery.indexOf(active.view.snapshot().target);
    return index < 0 ? undefined : active.gallery[index + step];
  }
  function readSnapshot() {
    const active = track;
    if (!active) return { available: watching, track: null };
    const { target, descriptor, source, notice, busy, navigationBlocked } = active.view.snapshot();
    const locked = !source || busy || active.action !== null || active.validating;
    return { available: watching, track: {
      element: active.element, name: target.name, title: active.title, notice, loaded: !!source, busy: busy || active.action !== null,
      show: !!descriptor && !locked,
      previous: !locked && !navigationBlocked && !!neighbor(active, -1),
      next: !locked && !navigationBlocked && !!neighbor(active, 1),
    } };
  }
  let snapshot = readSnapshot();
  function publish() {
    snapshot = readSnapshot();
    listeners.forEach(listener => listener());
  }
  function close() {
    const active = track;
    if (!active) return;
    track = null;
    active.unsubscribe();
    active.player.retain(null);
    active.element.remove();
    active.view.invalidate();
    publish();
  }
  function decodeFailed() {
    if (!track?.view.snapshot().source || track.element.getAttribute("src") !== track.view.snapshot().source) return;
    track.player.clear();
    track.view.decodeFailed();
  }
  async function readPage(active: Track, target: CachedMediaTarget) {
    const { thread, selection: { messageId } } = target;
    // Whole-chat history can retain a message after its topic has gone. Probe
    // the original topic in the local cache while keeping the parent gallery scope.
    if (thread.topicId === null && active.topicId !== null) {
      const topic = await client.getChatTopic({ thread: { ...thread, topicId: active.topicId } });
      if (track !== active || !validTopic(topic, thread, active.topicId)) return null;
    }
    const page = await client.openCachedMessage({ thread, messageId, limit: 50 });
    return validCachedHistory(page, thread, messageId) && (page.historyGeneration ?? null) === active.generation
      && cachedMediaObserved(target, page, true) ? page : null;
  }
  async function revalidate(active: Track) {
    active.validating = true;
    publish();
    try {
      let revision: number;
      do {
        revision = active.revision;
        const page = await readPage(active, active.view.snapshot().target);
        if (track !== active) return;
        if (revision === active.revision && !page) { close(); return; }
      } while (revision !== active.revision);
    } catch { if (track === active) close(); }
    finally { active.validating = false; if (track === active) publish(); }
  }
  function observe(change: CoreChange) {
    const active = track;
    if (!active) return;
    const { thread } = active.view.snapshot().target;
    const { accountId, chatId } = thread;
    if (cachedMediaScopeInvalidated(thread, change) || change.kind === "appLockChanged"
      || change.kind === "accountVoiceCaptureReset" && change.accountId === accountId) {
      close();
    } else if (change.kind === "account" && change.accountId === accountId
      || change.kind === "topics" && change.accountId === accountId && change.chatId === chatId) {
      ++active.revision;
      if (active.action === "move") close();
      else if (!active.validating && active.view.snapshot().source) void revalidate(active);
    }
  }
  function adopt(view: View, element: HTMLAudioElement, gallery: readonly CachedMediaTarget[], page: HistoryPage, title: string) {
    const { target, descriptor, source, busy } = view.snapshot();
    const origin = runtime(inventory, target.thread.accountId);
    const message = cachedMediaMessage(target, page);
    if (!watching || !host || !origin || busy || descriptor?.kind !== "audio" || !source
      || !message || element.getAttribute("src") !== source || track?.view === view) return false;
    close();
    const player = cachedMediaPlayer(() => view.snapshot().source);
    host.append(element);
    player.retain(element);
    element.addEventListener("error", decodeFailed);
    const stop = view.subscribe(() => {
      if (track?.view !== view) return;
      const current = view.snapshot();
      if (!current.busy && current.descriptor?.kind === "audio") player.retain(element);
      else if (!current.busy && current.descriptor) { close(); return; }
      publish();
    });
    track = { view, element, gallery, title, topicId: message.topicId, generation: page.historyGeneration ?? null, runtime: origin, player,
      unsubscribe: () => { stop(); element.removeEventListener("error", decodeFailed); }, revision: 0, validating: false, action: null };
    publish();
    return true;
  }
  async function move(step: -1 | 1) {
    const active = track;
    if (!active || !(step === -1 ? snapshot.track?.previous : snapshot.track?.next)) return;
    const from = active.view.snapshot().target, next = neighbor(active, step);
    if (!next) return;
    const revision = active.revision;
    const current = () => track === active && active.revision === revision;
    active.action = "move";
    publish();
    try {
      const page = await readPage(active, from);
      if (!current()) return;
      if (!page) { close(); return; }
      if (cachedMediaMoveObserved(from, next, page)) await active.view.move(next, current, active.player.clear);
    } catch { if (current()) close(); }
    finally { active.action = null; if (track === active) publish(); }
  }
  async function show(currentNavigation: () => boolean, select: (result: GlobalDestination) => void) {
    const active = track;
    if (!active || !snapshot.track?.show) return;
    const target = active.view.snapshot().target, { thread } = target;
    const revision = active.revision;
    const current = () => track === active && active.revision === revision && currentNavigation();
    active.action = "show";
    publish();
    try {
      const rows = await client.listChats({ accountId: thread.accountId, archived: null });
      if (!current()) return;
      const parent = rows.find(row => row.thread.accountId === thread.accountId && row.thread.chatId === thread.chatId && row.thread.topicId === null);
      if (!parent || thread.topicId !== null && parent.isForum !== true) { close(); return; }
      const topic = thread.topicId === null ? null : await client.getChatTopic({ thread });
      if (!current()) return;
      if (thread.topicId !== null && !validTopic(topic, parent.thread, thread.topicId)) { close(); return; }
      const page = await readPage(active, target);
      if (!current()) return;
      if (page) select({ parent, topic, page });
      else close();
    } catch { if (current()) close(); }
    finally { active.action = null; if (track === active) publish(); }
  }
  return {
    adopt, close, move, show, observe,
    attach: (element: HTMLDivElement | null) => { host = element; },
    setWatching(value: boolean) {
      if (watching === value) return;
      watching = value;
      if (!value && track) close();
      else publish();
    },
    setInventory(value: Inventory | null) {
      inventory = value;
      if (track && runtime(inventory, track.view.snapshot().target.thread.accountId) !== track.runtime) close();
    },
    snapshot: () => snapshot,
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
  };
}
