import { useLocale } from "../../i18n";
import { toTree } from "@telegraf/entity";
import { Fragment, useMemo, useState } from "react";
import type { ReactNode } from "react";
import type { MentionSelection, TextEntity } from "../../core";
import { ownProfileUser } from "../../core/ownProfile";

type Tree = ReturnType<typeof toTree>;
type Entity = NonNullable<Parameters<typeof toTree>[0]["entities"]>[number];
type OpenMention = (mention: MentionSelection) => void;
const maxDepth = 48;

function splitsSurrogate(text: string, index: number) {
  const before = text.charCodeAt(index - 1);
  const after = text.charCodeAt(index);
  return before >= 0xd800 && before <= 0xdbff && after >= 0xdc00 && after <= 0xdfff;
}

function httpAddress(address: string | undefined) {
  if (!address) return false;
  try {
    const { protocol } = new URL(address);
    return protocol === "http:" || protocol === "https:";
  } catch {
    return false;
  }
}

function asEntity(text: string, entity: TextEntity): Entity | undefined {
  const { offset, length, type } = entity;
  const span = { offset, length };
  switch (type) {
    case "bold": case "italic": case "underline": case "code": case "spoiler":
    case "pre": case "mention": case "hashtag": case "cashtag": case "bot_command": case "email":
      return { ...span, type };
    case "mention_name": return { ...span, type: "mention" };
    case "strike": return { ...span, type: "strikethrough" };
    case "blockquote": return { ...span, type: entity.collapsed ? "expandable_blockquote" : "blockquote" };
    case "phone": return { ...span, type: "phone_number" };
    case "url":
      if (httpAddress(text.slice(offset, offset + length))) return { ...span, type };
      break;
    case "text_url":
      if (entity.url && httpAddress(entity.url)) return { ...span, type: "text_link", url: entity.url };
      break;
    case "custom_emoji":
      if (entity.customEmojiId) return { ...span, type, custom_emoji_id: entity.customEmojiId };
      break;
  }
}

function messageTree(text: string, entities: readonly TextEntity[]): Tree | null {
  if (!Array.isArray(entities) || !entities.length) return [text];
  for (const entity of entities) {
    if (!entity) return null;
    const { offset, length } = entity;
    if (!Number.isSafeInteger(offset) || !Number.isSafeInteger(length) || offset < 0 || length <= 0 ||
      length > text.length - offset || splitsSurrogate(text, offset) || splitsSurrogate(text, offset + length)) {
      return null;
    }
  }

  // Stable sort keeps input order for identical spans; longer spans must enclose shorter ones.
  const sorted = [...entities].sort((a, b) => a.offset - b.offset || b.length - a.length);
  const ends: number[] = [];
  const mapped: Entity[] = [];
  for (const entity of sorted) {
    while (ends.length && entity.offset >= ends[ends.length - 1]) ends.pop();
    const end = entity.offset + entity.length;
    if ((ends.length && end > ends[ends.length - 1]) || ends.length >= maxDepth) return null;
    ends.push(end);
    const converted = asEntity(text, entity);
    if (converted) mapped.push(converted);
  }
  return toTree({ text, entities: mapped });
}

function focusRevealedText(element: HTMLSpanElement | null) {
  element?.focus({ preventScroll: true });
}

function Spoiler({ text, children }: { text: string; children: ReactNode }) {
  const { t } = useLocale();
  const [revealed, setRevealed] = useState(false);
  if (revealed) return <span ref={focusRevealedText} tabIndex={-1}>{children}</span>;
  return <button type="button" className="thread-spoiler" aria-label={t("Reveal spoiler")} onClick={() => setRevealed(true)}>
    <span aria-hidden="true">{text}</span>
  </button>;
}

function mentionTargets(entities: readonly TextEntity[]) {
  const targets = new Map<string, MentionSelection>();
  for (const entity of entities) {
    if (entity.type !== "mention_name" || !ownProfileUser(entity.userId)) continue;
    const { offset, length, userId } = entity;
    const ambiguous = entities.some(other => other !== entity &&
      (other.type === "mention" || other.type === "mention_name")
      && offset < other.offset + other.length && other.offset < offset + length);
    if (!ambiguous) targets.set(`${offset}:${length}`, { offset, length, userId });
  }
  return targets;
}

function containsDisclosure(tree: Tree): boolean {
  return tree.some(node => typeof node !== "string" && (node.type === "spoiler"
    || node.type === "expandable_blockquote" || containsDisclosure(node.children)));
}

function renderTree(tree: Tree, quoteLabel: string, targets?: Map<string, MentionSelection>, openMention?: OpenMention): ReactNode {
  return tree.map((node, i) => {
    if (typeof node === "string") return node;
    const children = renderTree(node.children, quoteLabel, targets, openMention);
    switch (node.type) {
      case "bold": return <strong key={i}>{children}</strong>;
      case "italic": return <em key={i}>{children}</em>;
      case "underline": return <u key={i}>{children}</u>;
      case "strikethrough": return <s key={i}>{children}</s>;
      case "code": return <code key={i}>{children}</code>;
      case "pre": return <pre key={i}><code>{children}</code></pre>;
      case "blockquote": return <blockquote key={i}>{children}</blockquote>;
      case "expandable_blockquote": return <details className="thread-quote" key={i}>
        <summary aria-label={quoteLabel} /><blockquote>{children}</blockquote>
      </details>;
      case "spoiler": return <Spoiler key={node.offset + ":" + node.text} text={node.text}>{children}</Spoiler>;
      case "mention": {
        const mention = targets?.get(`${node.offset}:${node.length}`);
        return mention && openMention && !containsDisclosure(node.children)
          ? <button type="button" className="thread-reference thread-mention" key={i} onClick={() => openMention(mention)}>{children}</button>
          : <span key={i} className="thread-reference">{children}</span>;
      }
      case "url": case "text_link": case "hashtag": case "cashtag":
      case "bot_command": case "email": case "phone_number":
        return <span key={i} className="thread-reference">{children}</span>;
      default: return <Fragment key={i}>{children}</Fragment>;
    }
  });
}

export function RichText({ text, entities, openMention }: {
  text: string; entities: readonly TextEntity[]; openMention?: OpenMention;
}) {
  const { t } = useLocale();
  return useMemo(() => {
    const tree = messageTree(text, entities);
    // Invalid formatting must not turn a supplied known spoiler into visible
    // plaintext. Its safe range is unknown: conceal the whole literal instead
    // of guessing a corrected span. Existing explicit disclosure does the rest.
    if (tree === null && text && Array.isArray(entities) && entities.some(entity => entity?.type === "spoiler")) {
      return <Spoiler key={"opaque:" + text} text={text}>{text}</Spoiler>;
    }
    return renderTree(tree ?? [text], t("Quoted text"), tree && openMention ? mentionTargets(entities) : undefined, openMention);
  }, [text, entities, openMention, t]);
}
