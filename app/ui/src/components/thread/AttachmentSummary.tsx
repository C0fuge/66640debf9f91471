import { useLocale, translate, type Locale } from "../../i18n";
import { useState, type ReactNode } from "react";
import { Clapperboard, EyeOff, File, FileText, Film, Image, Mic, Music2, Paperclip, Sticker } from "lucide-react";
import type { AlbumAttachment, Attachment, Message, ThreadKey } from "../../core";
import { selectAlbumAttachment } from "./albumAttachments";

const labels: Record<string, string> = {
  photo: "Photo", video: "Video", gif: "GIF", sticker: "Sticker", voice: "Voice message",
  video_note: "Video note", music: "Audio", document: "Document", other: "Attachment",
};

const mediaIcons = {
  photo: Image, video: Film, gif: Clapperboard, sticker: Sticker, voice: Mic,
  video_note: Film, round: Film, music: Music2, document: FileText,
} as const;

export function MediaKindIcon({ kind }: { kind: string }) {
  const Icon = Object.hasOwn(mediaIcons, kind) ? mediaIcons[kind as keyof typeof mediaIcons] : File;
  return <span className="media-kind-icon" data-kind={kind} aria-hidden="true"><Icon size={21} strokeWidth={1.75} /></span>;
}

function label(kind: string) {
  return Object.hasOwn(labels, kind) ? labels[kind] : "Attachment";
}

export function attachmentBytes(value: string | null, locale: Locale = "en"): string | null {
  if (value === null || value.length > 20 || !/^(0|[1-9][0-9]*)$/.test(value)) return null;
  const count = BigInt(value);
  if (count > 18446744073709551615n) return null;
  return translate(locale, count === 1n ? "{count} byte" : "{count} bytes", { count: new Intl.NumberFormat(locale === "ru" ? "ru-RU" : "en-US").format(count) });
}

function safeNumber(value: number | null): value is number {
  return value !== null && Number.isSafeInteger(value) && value >= 0;
}

export function attachmentFacts(attachment: Attachment, locale: Locale = "en"): string[] {
  const facts: string[] = [];
  if (!Object.hasOwn(labels, attachment.kind)) facts.push(attachment.kind);
  if (attachment.mime) facts.push(attachment.mime);
  const bytes = attachmentBytes(attachment.bytes, locale);
  if (bytes !== null) facts.push(bytes);
  if (safeNumber(attachment.width) && safeNumber(attachment.height)) facts.push(translate(locale, "{width} × {height} px", { width: attachment.width, height: attachment.height }));
  else if (safeNumber(attachment.width)) facts.push(translate(locale, "{width} px wide", { width: attachment.width }));
  else if (safeNumber(attachment.height)) facts.push(translate(locale, "{height} px tall", { height: attachment.height }));
  if (safeNumber(attachment.durationSeconds)) {
    const seconds = attachment.durationSeconds;
    const minutes = Math.floor(seconds / 60);
    facts.push(`${minutes}:${String(seconds % 60).padStart(2, "0")}`);
  }
  return facts;
}

export function attachmentRevealKey(thread: ThreadKey, message: Message, attachmentId?: string): string {
  const a = attachmentId === undefined ? message.attachment : selectAlbumAttachment(message, attachmentId);
  const fields = [thread.accountId, thread.chatId, thread.topicId, message.topicId, message.rowKey, message.messageId,
    a?.kind, a?.name, a?.mime, a?.bytes, a?.width, a?.height, a?.durationSeconds, a?.hasSpoiler];
  if (attachmentId !== undefined) fields.push(attachmentId);
  return JSON.stringify(fields);
}

function focusDetails(element: HTMLDivElement | null) {
  element?.focus({ preventScroll: true });
}

function AttachmentDetails({ attachment, identity, children }: { attachment: Attachment; identity: string; children?: ReactNode }) {
  const { t, renderNotice, locale } = useLocale();
  const [revealed, setRevealed] = useState<string | null>(null);
  if (attachment.hasSpoiler && revealed !== identity) {
    return <div className="attachment-card attachment-card-hidden">
      <span className="media-kind-icon" aria-hidden="true"><EyeOff size={18} strokeWidth={1.75} /></span>
      <button type="button" className="thread-attachment-reveal" onClick={() => setRevealed(identity)}>{t("Reveal attachment details")}</button>
    </div>;
  }
  const facts = attachmentFacts(attachment, locale);
  return <div className="attachment-card">
    <MediaKindIcon kind={attachment.kind} />
    <div className="thread-media thread-attachment" title={[attachment.name, ...facts].filter(Boolean).join(" · ")} ref={attachment.hasSpoiler ? focusDetails : undefined}
      tabIndex={attachment.hasSpoiler ? -1 : undefined}>
      <strong className={attachment.name ? "attachment-kind-label" : "thread-attachment-name"}>{renderNotice(label(attachment.kind))}</strong>
      {attachment.name && <span className="thread-attachment-name" dir="auto">{attachment.name}</span>}
      {facts.length > 0 && <span className="thread-attachment-facts" dir="auto">{facts.join(" · ")}</span>}
    </div>
    {children && <div className="attachment-controls">{children}</div>}
  </div>;
}

function isUnconfirmed(message: Message) {
  return message.messageId.startsWith("local:") || message.delivery === "sending" || message.delivery === "failed";
}

export function AttachmentSummary({ thread, message, children }: { thread: ThreadKey; message: Message; children?: ReactNode }) {
  const { t, renderNotice } = useLocale();
  if (message.deleted) return null;
  if (isUnconfirmed(message)) {
    return message.mediaKind || message.attachment ? <div className="attachment-card">
      <span className="media-kind-icon" aria-hidden="true"><Paperclip size={18} strokeWidth={1.75} /></span>
      <span className="thread-media">{t("Attachment")}</span>
    </div> : null;
  }
  if (!message.attachment) {
    const kind = message.mediaKind ? label(message.mediaKind) : null;
    return kind && message.mediaKind ? <div className="attachment-card">
      <MediaKindIcon kind={message.mediaKind} />
      <div className="thread-media thread-attachment">
        <span className="thread-attachment-name">{kind === "Attachment" ? t("Attachment") : t("{kind} attachment", { kind: renderNotice(kind) })}</span>
      </div>
      {children && <div className="attachment-controls">{children}</div>}
    </div> : null;
  }
  return <AttachmentDetails attachment={message.attachment} identity={attachmentRevealKey(thread, message)}>{children}</AttachmentDetails>;
}

export function AlbumAttachments({ thread, message, items, actions }: {
  thread: ThreadKey; message: Message; items: readonly AlbumAttachment[]; actions: (attachmentId: string) => ReactNode;
}) {
  const { t } = useLocale();
  if (message.deleted) return null;
  if (isUnconfirmed(message)) return <div className="thread-media">{t("Attachment")}</div>;
  return <ul className="thread-album" role="list" aria-label={t("Album attachments")}>
    {items.map((item, index) => <li key={item.attachmentId} aria-label={t("Attachment {number}", { number: index + 1 })}>
      <AttachmentDetails attachment={item} identity={attachmentRevealKey(thread, message, item.attachmentId)}>
        {actions(item.attachmentId)}
      </AttachmentDetails>
    </li>)}
  </ul>;
}
