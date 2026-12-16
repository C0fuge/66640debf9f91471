import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import type { CoreClient, MemberPreview, TextEntity, ThreadKey } from "../../core";
import { useLocale } from "../../i18n";
import { useStreamerMode } from "../../preferences/PreferencesProvider";
import {
  applyComposerChoice, composerToken, emojiChoices, mentionChoices, readMentionMembers,
  type ComposerChoice, type ComposerToken,
} from "./suggestions";

interface Draft { text: string; entities: readonly TextEntity[] }
interface Selection { value: string; token: ComposerToken }
type Directory = { state: "loaded"; members: readonly MemberPreview[] } | { state: "loading" | "failed" };

export function useComposerSuggestions({ client, thread, editable, allowMentions, allowLinkedMentions, draft, latestDraft, textarea, edit }: {
  client: CoreClient; thread: ThreadKey; editable: boolean; allowMentions: boolean; allowLinkedMentions: boolean;
  draft: Draft; latestDraft: () => Draft; textarea: RefObject<HTMLTextAreaElement | null>;
  edit: (value: { text: string; entities: TextEntity[] }) => void;
}) {
  const { t } = useLocale();
  const streamer = useStreamerMode();
  const listId = useId();
  const [selection, setSelection] = useState<Selection | null>(null);
  const [directory, setDirectory] = useState<Directory | null>(null);
  const [highlight, setHighlight] = useState({ key: "", index: 0 });
  const selectedNow = useRef<Selection | null>(null);
  const generation = useRef(0);
  const loaded = useRef<Directory | null>(null);
  const composing = useRef<string | null>(null);
  const dismissed = useRef<Selection | null>(null);
  const editedHere = useRef(false);
  const desiredCaret = useRef<{ text: string; position: number } | null>(null);
  const options = useRef<HTMLUListElement>(null);

  const close = useCallback(() => {
    selectedNow.current = null;
    setSelection(null);
  }, []);
  const resetMembers = useCallback(() => {
    ++generation.current;
    loaded.current = null;
    setDirectory(null);
    if (selectedNow.current?.token.symbol === "@") {
      editedHere.current = false;
      close();
    }
  }, [close]);
  const reset = useCallback(() => {
    resetMembers();
    dismissed.current = null;
    editedHere.current = false;
    desiredCaret.current = null;
    close();
  }, [close, resetMembers]);
  useLayoutEffect(() => {
    reset();
    return () => { ++generation.current; };
  }, [client, thread.accountId, thread.chatId, thread.topicId, reset]);
  useLayoutEffect(() => {
    if (!editable) close();
  }, [editable, close]);
  useLayoutEffect(() => {
    if (!allowMentions) resetMembers();
  }, [allowMentions, resetMembers]);

  function inspect(input: HTMLTextAreaElement) {
    if (!editable || composing.current !== null || document.activeElement !== input) return;
    const previous = dismissed.current;
    if (previous?.value === input.value && input.selectionStart >= previous.token.start
      && input.selectionEnd <= previous.token.end) return;
    dismissed.current = null;
    const token = composerToken(input.value, input.selectionStart, input.selectionEnd);
    if (!token || token.symbol === "@" && !allowMentions) {
      close();
      return;
    }
    const observed = { value: input.value, token };
    selectedNow.current = observed;
    setSelection(observed);
  }

  const token = editable && selection?.value === draft.text ? selection.token : null;
  const mention = allowMentions && token?.symbol === "@";
  useEffect(() => {
    if (!mention || loaded.current) return;
    let active = true;
    const original = generation.current;
    const current = () => active && generation.current === original && selectedNow.current?.token.symbol === "@";
    setDirectory({ state: "loading" });
    void readMentionMembers(client, thread, current).then(members => {
      if (!current() || members === null) return;
      const result = { state: "loaded", members } as const;
      loaded.current = result;
      setDirectory(result);
    }, () => {
      if (!current()) return;
      setDirectory({ state: "failed" });
    });
    return () => { active = false; };
  }, [client, thread.accountId, thread.chatId, thread.topicId, mention]);

  const choices = !token ? [] : token.symbol === ":" ? emojiChoices(token.query)
    : mention && directory?.state === "loaded" ? mentionChoices(directory.members, token.query, !streamer, allowLinkedMentions) : [];
  const visibleChoices = token ? choices.filter(choice => applyComposerChoice(draft.text, draft.entities, token, choice) !== null) : [];
  const key = token ? JSON.stringify([token.symbol, token.start, token.query]) : "";
  const activeIndex = key === highlight.key ? Math.min(highlight.index, visibleChoices.length - 1) : 0;
  const hint = visibleChoices.length || !token ? "" : token.symbol === ":" ? t("No matching emoji.")
    : !mention ? "" : directory?.state === "failed" ? t("Could not load group members.")
      : directory?.state === "loaded" ? t("No matching members.") : t("Loading group members…");
  const optionId = (index: number) => `${listId}-${index}`;
  useLayoutEffect(() => {
    if (!visibleChoices.length) return;
    options.current?.children[activeIndex]?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [activeIndex, key, visibleChoices.length]);

  function choose(choice: ComposerChoice) {
    const input = textarea.current;
    const observed = selectedNow.current;
    if (!input || !observed || observed !== selection || !editable || composing.current !== null || document.activeElement !== input
      || choice.kind !== "emoji" && (!allowMentions || loaded.current?.state !== "loaded")
      || choice.kind === "linkedMention" && (!allowLinkedMentions || streamer)) return false;
    const { text, entities } = latestDraft();
    if (text !== observed.value || text !== input.value || input.selectionStart !== observed.token.end
      || input.selectionEnd !== observed.token.end) return false;
    const value = applyComposerChoice(text, entities, observed.token, choice);
    if (!value) return false;
    close();
    desiredCaret.current = value;
    edit({ text: value.text, entities: value.entities });
    return true;
  }
  useLayoutEffect(() => {
    const input = textarea.current;
    const destination = desiredCaret.current;
    if (!input || !destination || input.value !== destination.text) return;
    desiredCaret.current = null;
    input.setSelectionRange(destination.position, destination.position);
  }, [draft.text, textarea]);

  function isComposing(event: KeyboardEvent<HTMLTextAreaElement>) {
    return event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229 || composing.current !== null;
  }

  function keydown(event: KeyboardEvent<HTMLTextAreaElement>): boolean {
    if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || isComposing(event) || !token) return false;
    if (event.key === "Escape" && (visibleChoices.length || hint)) {
      dismissed.current = { value: draft.text, token };
      close();
    } else {
      if (!visibleChoices.length) return false;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const move = event.key === "ArrowDown" ? 1 : -1;
        setHighlight({ key, index: (activeIndex + move + visibleChoices.length) % visibleChoices.length });
      } else if (event.key === "Enter" || event.key === "Tab") {
        if (!event.repeat && !choose(visibleChoices[activeIndex])) close();
      } else return false;
    }
    event.preventDefault();
    return true;
  }

  return {
    reset, resetMembers, isComposing, keydown,
    input: (input: HTMLTextAreaElement) => { editedHere.current = true; inspect(input); },
    selection: (input: HTMLTextAreaElement) => { if (editedHere.current) inspect(input); },
    blur: () => { composing.current = null; dismissed.current = null; editedHere.current = false; close(); },
    compositionStart: (input: HTMLTextAreaElement) => { composing.current = input.value; close(); },
    compositionEnd: (input: HTMLTextAreaElement) => {
      const previous = composing.current;
      composing.current = null;
      if (previous !== input.value) {
        editedHere.current = true;
        inspect(input);
      }
    },
    accessibility: visibleChoices.length ? {
      "aria-controls": listId, "aria-autocomplete": "list" as const, "aria-activedescendant": optionId(activeIndex),
    } : undefined,
    popup: visibleChoices.length ? <ul className="composer-suggestions" id={listId} ref={options} role="listbox"
      aria-label={token?.symbol === "@" ? t("Member suggestions") : t("Emoji suggestions")}>
      {visibleChoices.map((choice, index) => <li key={choice.kind === "linkedMention" ? `user:${choice.userId}` : choice.kind === "emoji" ? choice.code : choice.username}
        id={optionId(index)} role="option" aria-selected={index === activeIndex} onMouseDown={event => event.preventDefault()}
        onClick={() => choose(choice)}>
        {choice.kind === "emoji" ? <><span>{choice.emoji}</span><bdi>:{choice.code}:</bdi></>
          : choice.kind === "mention" ? <><bdi>@{choice.username}</bdi>{choice.name && <small dir="auto">{choice.name}</small>}</>
          : <bdi>{choice.name}</bdi>}
      </li>)}
    </ul> : hint ? <p className="composer-suggestion-hint" role="status">{hint}</p> : null,
  };
}
