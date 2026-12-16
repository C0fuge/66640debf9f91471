import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { CoreChange, CoreClient, ThreadKey } from "../core";
import {
  validChatWallpaper, validWallpaperTarget, wallpaperPresets,
  type ChatWallpaperView, type WallpaperImage, type WallpaperPreset,
} from "../core/chatWallpaper";
import { useLocale } from "../i18n";
import { useSnapshot } from "./useSnapshot";
import "./chat-wallpaper.css";

const presetLabel = {
  dune: "Dune", lagoon: "Lagoon", orchard: "Orchard", dusk: "Dusk", ember: "Ember",
  slate: "Slate", honey: "Honey", tide: "Tide", thicket: "Thicket", paper: "Paper",
} as const;

function useWallpaper(client: CoreClient, { accountId, chatId }: ThreadKey) {
  const [generation, setGeneration] = useState(0);
  const read = useCallback(async () => {
    const thread = { accountId, chatId, topicId: null } as const;
    const value = await client.getChatWallpaper?.({ thread });
    if (!validChatWallpaper(value, thread)) throw new Error("Invalid chat background");
    return { value, generation };
  }, [client, accountId, chatId, generation]);
  const relevant = useCallback((event: CoreChange) =>
    event.kind === "chatWallpaperChanged" && event.accountId === accountId && event.chatId === chatId
    || event.kind === "account" && event.accountId === accountId
    || event.kind === "reset" || event.kind === "storageUnavailable", [accountId, chatId]);
  const { data, error, retry } = useSnapshot(client, read, relevant, undefined, !!client.getChatWallpaper && validWallpaperTarget(accountId, chatId));
  const current = !error && data?.generation === generation
    && data.value.thread.accountId === accountId && data.value.thread.chatId === chatId ? data.value : undefined;
  return { current, error, retry: () => { setGeneration(value => value + 1); retry(); } };
}

export function ChatWallpaperLayer({ client, thread }: { client: CoreClient; thread: ThreadKey }) {
  const { current } = useWallpaper(client, thread);
  const image = current?.image;
  const [picture, setPicture] = useState<{ image: WallpaperImage; url: string; loaded: boolean }>();
  useEffect(() => {
    if (!image) return;
    const bytes = Uint8Array.from(atob(image.bytesBase64), char => char.charCodeAt(0));
    const url = URL.createObjectURL(new Blob([bytes], { type: image.mime }));
    setPicture({ image, url, loaded: false });
    return () => URL.revokeObjectURL(url);
  }, [image]);

  if (current?.preset) return <div aria-hidden="true" className="chat-wallpaper-layer chat-wallpaper-preset" data-wallpaper={current.preset}/>;
  if (image && picture?.image === image) {
    const { url, loaded } = picture;
    return <img alt="" aria-hidden="true" draggable={false} className="chat-wallpaper-layer chat-wallpaper-image"
      data-loaded={loaded} src={url} onLoad={() => {
        setPicture(value => value?.url === url ? { ...value, loaded: true } : value);
      }} onError={() => {
        URL.revokeObjectURL(url);
        setPicture(value => value?.url === url ? undefined : value);
      }}/>;
  }
  return null;
}

export function ChatWallpaperEditor({ client, thread, chooseFile }: {
  client: CoreClient; thread: ThreadKey; chooseFile: boolean;
}) {
  const { t } = useLocale();
  const opener = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  if (!client.getChatWallpaper || !client.setChatWallpaper || !validWallpaperTarget(thread.accountId, thread.chatId)) return null;
  return <>
    <button ref={opener} type="button" aria-haspopup="dialog" onClick={() => setOpen(true)}>{t("Chat background")}</button>
    {open && <ChatWallpaperDialog client={client} thread={thread} chooseFile={chooseFile} close={() => {
      setOpen(false);
      opener.current?.focus();
    }}/>}
  </>;
}

type Selection = "current" | WallpaperPreset | null;

function ChatWallpaperDialog({ client, thread, chooseFile, close }: {
  client: CoreClient; thread: ThreadKey; chooseFile: boolean; close: () => void;
}) {
  const { t } = useLocale();
  const title = useId();
  const field = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const mounted = useRef(false);
  const pending = useRef(false);
  const { current, error, retry } = useWallpaper(client, thread);
  const [draft, setDraft] = useState<{ revision: string; preset: Selection }>();
  const [busy, setBusy] = useState(false);
  const [writeIssue, setWriteIssue] = useState(false);
  const changed = !!draft && !!current && draft.revision !== current.revision;
  const actual = current?.image ? "current" : current?.preset ?? null;
  const selected = draft?.preset === undefined ? actual : draft.preset;
  const blocked = !current || changed || error || writeIssue || busy;

  useLayoutEffect(() => {
    const element = dialog.current;
    element?.showModal();
    cancel.current?.focus();
    mounted.current = true;
    return () => {
      mounted.current = false;
      element?.close();
    };
  }, []);

  async function save(pick: boolean) {
    if (!current || blocked || pending.current || !pick && (selected === "current" || selected === actual)) return;
    const { getChatWallpaper, setChatWallpaper, chooseChatWallpaper } = client;
    if (!getChatWallpaper || !setChatWallpaper || pick && (!chooseFile || !chooseChatWallpaper)) return;
    const input = { thread: current.thread, expectedRevision: current.revision };
    let result: ChatWallpaperView | null;
    pending.current = true;
    setBusy(true);
    try {
      if (pick && chooseChatWallpaper) result = await chooseChatWallpaper(input);
      else if (selected !== "current") result = await setChatWallpaper({ ...input, preset: selected });
      else return;
      if (!mounted.current || result === null && pick) return;
      if (!validChatWallpaper(result, current.thread)
        || (pick ? !result.image : result.image !== null || result.preset !== selected)) {
        setWriteIssue(true);
        return;
      }
      close();
    } catch {
      if (mounted.current) setWriteIssue(true);
    } finally {
      pending.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  return <dialog ref={dialog} className="chat-wallpaper-dialog" aria-labelledby={title} aria-busy={busy}
    onKeyDown={event => { if (event.key === "Escape") event.stopPropagation(); }}
    onCancel={event => { event.preventDefault(); if (!pending.current) close(); }}>
    <h2 id={title}>{t("Chat background")}</h2>
    <fieldset disabled={blocked}>
      <legend>{t("Background for this chat")}</legend>
      <label className="chat-wallpaper-choice">
        <input type="radio" name={field} checked={selected === null} onChange={() => current && setDraft({ revision: current.revision, preset: null })}/>
        {t("Use global background")}
      </label>
      {current?.image && <label className="chat-wallpaper-choice">
        <input type="radio" name={field} checked={selected === "current"} onChange={() => setDraft({ revision: current.revision, preset: "current" })}/>
        {t("Current picture")}
      </label>}
      <div className="chat-wallpaper-grid">
        {wallpaperPresets.map(preset => <label key={preset} className="chat-wallpaper-choice">
          <input type="radio" name={field} checked={selected === preset} onChange={() => current && setDraft({ revision: current.revision, preset })}/>
          <span aria-hidden="true" className="chat-wallpaper-preset chat-wallpaper-swatch" data-wallpaper={preset}/>
          {t(presetLabel[preset])}
        </label>)}
      </div>
    </fieldset>
    {(changed || error || writeIssue) && <p role="status">{t("Reload the chat background before saving.")}</p>}
    {!current && !error && <p role="status">{t("Loading chat background…")}</p>}
    <div className="chat-wallpaper-actions">
      <button ref={cancel} type="button" disabled={busy} onClick={close}>{t("Cancel")}</button>
      {chooseFile && client.chooseChatWallpaper && <button type="button" disabled={blocked} onClick={() => void save(true)}>{t("Choose a picture…")}</button>}
      <button type="button" disabled={blocked || selected === actual || selected === "current"} onClick={() => void save(false)}>{t("Apply background")}</button>
      {(error || changed || writeIssue) && <button type="button" disabled={busy} onClick={() => {
        setDraft(undefined);
        setWriteIssue(false);
        retry();
      }}>{t("Reload")}</button>}
    </div>
  </dialog>;
}
