import type { ChatWallpaperChoice, ChatWallpaperView, WallpaperImage, WallpaperPreset, WallpaperThread } from "../../src/core/chatWallpaper";
import type { CoreChange, CoreClient } from "../../src/core";
import {
  notificationThreadKey,
  type ChatNotificationMode, type NotificationException, type NotificationExceptionsParams,
  type NotificationThread, type SetChatNotificationMode, type SetChatNotificationSound,
} from "../../src/core/chatNotifications";

export function notificationExceptionsFixture(publish: (change: CoreChange) => void) {
  const values: NotificationException[] = [
    { thread: { accountId: "Alpha", chatId: "chat", topicId: null }, title: "Shared private title <literal>",
      mode: "always", muted: true, customSound: false },
    { thread: { accountId: "Beta", chatId: "chat", topicId: null }, title: "Shared private title <literal>",
      mode: "always", muted: false, customSound: true },
    { thread: { accountId: "Beta", chatId: "older-chat", topicId: null }, title: "Older mute-only title",
      mode: "default", muted: true, customSound: false },
  ];
  let lineage = 0;
  const revisions = new Map(values.map(item => [notificationThreadKey(item.thread), (++lineage).toString(16).padStart(64, "0")]));
  const writes: SetChatNotificationMode[] = [];
  const soundWrites: SetChatNotificationSound[] = [];
  const soundRevisions = new Map(revisions);
  let cancelNextSound = false;
  const lists: NotificationExceptionsParams[] = [];
  const wallpapers = new Map<string, ChatWallpaperView>();
  const wallpaperWrites: (ChatWallpaperChoice & { preset: WallpaperPreset | null })[] = [];
  function wallpaper(thread: WallpaperThread): ChatWallpaperView {
    return wallpapers.get(notificationThreadKey(thread)) ?? {
      thread, image: null, preset: null, revision: "0".repeat(64),
    };
  }
  let outgoing: (() => void) | undefined, hold = false;
  function find(thread: NotificationThread) {
    const row = values.find(item => notificationThreadKey(item.thread) === notificationThreadKey(thread));
    if (!row || thread.topicId !== null) throw { code: "not_found" };
    return row;
  }
  function change(thread: NotificationThread, mode: ChatNotificationMode) {
    find(thread).mode = mode;
    publish({ kind: "chatNotificationModeChanged", accountId: thread.accountId, chatId: thread.chatId });
  }
  function sound(thread: NotificationThread) {
    return { thread: structuredClone(thread), customSound: find(thread).customSound, revision: soundRevisions.get(notificationThreadKey(thread))! };
  }
  function updateSound(request: SetChatNotificationSound, customSound: boolean) {
    const { thread, expectedRevision } = request;
    if (expectedRevision !== sound(thread).revision) throw { code: "conflict" };
    soundWrites.push(structuredClone(request));
    if (customSound && cancelNextSound) { cancelNextSound = false; return null; }
    find(thread).customSound = customSound;
    soundRevisions.set(notificationThreadKey(thread), (++lineage).toString(16).padStart(64, "0"));
    publish({ kind: "chatNotificationModeChanged", accountId: thread.accountId, chatId: thread.chatId });
    return sound(thread);
  }
  return {
    enable(client: CoreClient) {
      client.getChatNotificationMode = async ({ thread }) => ({
        thread: structuredClone(thread), mode: find(thread).mode, revision: revisions.get(notificationThreadKey(thread))!,
      });
      client.setChatNotificationMode = async request => {
        writes.push(structuredClone(request));
        if (hold) { hold = false; await new Promise<void>(resolve => { outgoing = resolve; }); }
        const { thread, expectedMode, mode, expectedRevision } = request;
        if (find(thread).mode !== expectedMode || revisions.get(notificationThreadKey(thread)) !== expectedRevision) throw { code: "conflict" };
        change(thread, mode);
        return { thread: structuredClone(thread), mode, revision: expectedRevision };
      };
      client.getChatNotificationSound = async ({ thread }) => sound(thread);
      client.chooseChatNotificationSound = async request => updateSound(request, true);
      client.resetChatNotificationSound = async request => updateSound(request, false)!;
      client.listChatNotificationExceptions = async params => {
        lists.push(structuredClone(params));
        if (params.cursor === "older-page") return { items: structuredClone(values.slice(2)) };
        if (params.cursor) throw { code: "invalid_request" };
        return { items: structuredClone(values.slice(0, 2)), nextCursor: "older-page" };
      };
      client.getChatWallpaper = async ({ thread }) => structuredClone(wallpaper(thread));
      client.setChatWallpaper = async request => {
        const { thread, expectedRevision, preset } = request;
        if (expectedRevision !== wallpaper(thread).revision) throw { code: "conflict" };
        wallpaperWrites.push(structuredClone(request));
        const value = { thread, preset, image: null, revision: (++lineage).toString(16).padStart(64, "0") };
        wallpapers.set(notificationThreadKey(thread), value);
        publish({ kind: "chatWallpaperChanged", accountId: thread.accountId, chatId: thread.chatId });
        return structuredClone(value);
      };
      publish({ kind: "inventory" });
    },
    replaceWallpaperImage(thread: WallpaperThread, image: WallpaperImage) {
      wallpapers.set(notificationThreadKey(thread), {
        thread, preset: null, image, revision: (++lineage).toString(16).padStart(64, "0"),
      });
      publish({ kind: "chatWallpaperChanged", accountId: thread.accountId, chatId: thread.chatId });
    },
    wallpaperWrites: () => wallpaperWrites,
    writes: () => writes,
    soundWrites: () => soundWrites,
    cancelSound() { cancelNextSound = true; },
    lists: () => lists,
    holdNext() { hold = true; },
    release() { const resume = outgoing; outgoing = undefined; resume?.(); },
    held: () => !!outgoing,
    replace(thread: NotificationThread) {
      revisions.set(notificationThreadKey(thread), (++lineage).toString(16).padStart(64, "0"));
      change(thread, find(thread).mode);
    },
  };
}
