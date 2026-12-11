import { useLayoutEffect, useRef, useState } from "react";
import type { ChannelCommentRequest, CoreClient, ReplyPreview, ReplySelection, TextEntity, ThreadKey } from "../../core";
import { commentText, validChannelCommentReceipt, validChannelCommentRequest } from "../../core/channelComments";
import { useLocale } from "../../i18n";
import { MessagePreview } from "../../preferences/MessagePreview";
import { useSendWithCtrlEnter, useStreamerMode } from "../../preferences/PreferencesProvider";
import { editDraftEntities, supportedDraftFormatting, toggleDraftFormatting, type DraftFormatting } from "../composer/drafts";
import { RichText } from "./RichText";
import { outcomeUnknown } from "./actions";
import type { channelCommentWork } from "./channelCommentWork";
import type { CommentReview } from "./discoveryReads";
import { failureCode } from "./shared";

export function ChannelCommentComposer({ client, thread, selection, review, available, entityCapability, work, phase, current, consume, adopt }: {
  client: CoreClient;
  thread: ThreadKey;
  selection: ReplySelection;
  review: CommentReview | null;
  available: boolean;
  entityCapability: unknown;
  work: ReturnType<typeof channelCommentWork>;
  phase: ReturnType<ReturnType<typeof channelCommentWork>["phase"]>;
  current: (review: CommentReview) => boolean;
  consume: (review: CommentReview) => boolean;
  adopt: (review: CommentReview, item: ReplyPreview) => void;
}) {
  const { t, renderNotice } = useLocale();
  const ctrlEnter = useSendWithCtrlEnter();
  const maskSubmitted = useStreamerMode() && phase !== null;
  const field = useRef<HTMLTextAreaElement>(null);
  const mounted = useRef(false);
  const latest = useRef({ available, current });
  useLayoutEffect(() => { latest.current = { available, current }; }, [available, current]);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const [text, setText] = useState("");
  const [entities, setEntities] = useState<TextEntity[]>([]);
  const [notice, setNotice] = useState("");
  const [pending, setPending] = useState<{ review: CommentReview; text: string; entities: TextEntity[] } | null>(null);
  const styles = supportedDraftFormatting(entityCapability && typeof entityCapability === "object" && "types" in entityCapability
    && Array.isArray(entityCapability.types) && entityCapability.types.includes("strike")
    ? { types: [...entityCapability.types, "strikethrough"] }
    : entityCapability);
  const canEdit = available && phase === null;
  const canSend = canEdit && review !== null && !review.used && current(review) && commentText(text)
    && entities.every(entity => styles.some(([type]) => type === entity.type));

  function format(type: DraftFormatting) {
    const element = field.current;
    if (!element || !canEdit) return;
    const next = toggleDraftFormatting(text, entities, type, element.selectionStart, element.selectionEnd);
    if (!next) return;
    setEntities(next);
    element.focus();
  }

  async function send() {
    const sendComment = client.sendChannelComment;
    if (!sendComment || !canSend || !review || !latest.current.available || !latest.current.current(review)) return;
    const input: ChannelCommentRequest = { thread, selection, context: review.context, text,
      ...(entities.length ? { entities: entities.map(span => span.type === "strikethrough" ? { ...span, type: "strike" } : span) } : {}) };
    if (!validChannelCommentRequest(input)) return;
    const finish = work.begin();
    if (!finish) {
      if (work.phase() === null) setNotice("Could not send this comment. Your draft was kept.");
      return;
    }
    if (!consume(review)) { finish(false); return; }
    setNotice("");
    setPending({ review, text, entities });
    let unknown = false;
    try {
      const result = await sendComment.call(client, input);
      if (!validChannelCommentReceipt(result, input, review.discussion)) throw { outcomeUnknown: true };
      if (mounted.current && latest.current.available && latest.current.current(review)) {
        adopt(review, result.item);
        setNotice("Comment sent.");
      }
      if (mounted.current) { setText(""); setEntities([]); }
    } catch (error) {
      unknown = outcomeUnknown(error) || ["unavailable", "internal", undefined].includes(failureCode(error));
      if (mounted.current && !unknown) setNotice("Could not send this comment. Your draft was kept.");
    } finally {
      finish(unknown);
      if (mounted.current) setPending(null);
    }
  }

  if (!review && !text && !phase && !notice) return null;
  return <form className="channel-comment-form" onSubmit={event => {
    event.preventDefault();
    if (event.nativeEvent.isTrusted) void send();
  }}>
    {phase === "pending" && <div className="channel-comment-echo" role="status">
      <span>{t("Sending comment…")}</span>
      {pending && current(pending.review) && <div dir="auto"><MessagePreview>
        <RichText text={pending.text} entities={pending.entities}/>
      </MessagePreview></div>}
    </div>}
    {phase === "unknown" && <p role="status">{t("The comment could not be confirmed. Check this discussion before sending again.")}</p>}
    {notice && phase === null && <p role="status">{renderNotice(notice)}</p>}
    {phase === null && text && (!review || review.used) && <p>{t("Refresh comments to review this discussion before sending.")}</p>}
    {styles.length > 0 && <details className="composer-formatting">
      <summary>{t("Formatting")}</summary>
      <div className="composer-file-toolbar" aria-label={t("Formatting")}>
        {styles.map(([type, label]) => <button key={type} type="button" disabled={!canEdit}
          onMouseDown={event => event.preventDefault()} onClick={() => format(type)}>{t(label)}</button>)}
      </div>
      {!maskSubmitted && entities.length > 0 && <div className="channel-comment-format-preview" dir="auto"><RichText text={text} entities={entities}/></div>}
    </details>}
    <div className="channel-comment-entry">
      <textarea ref={field} rows={2} value={maskSubmitted ? "" : text} readOnly={!canEdit} aria-label={t("Comment")}
        placeholder={t(maskSubmitted ? "Message hidden" : "Write a comment…")}
        onChange={event => {
          const next = event.currentTarget.value;
          if ([...next].length > 4096) return;
          setEntities(editDraftEntities(text, next, entities));
          setText(next); setNotice("");
        }}
        onKeyDown={event => {
          if (event.nativeEvent.isComposing || event.key === "Process") return;
          if ((event.ctrlKey || event.metaKey) && !event.altKey) {
            const style = styles.find(([, , key, shift]) => key === event.key.toLowerCase() && shift === event.shiftKey);
            if (style) { event.preventDefault(); if (!event.repeat) format(style[0]); return; }
          }
          if (event.key !== "Enter" || event.shiftKey || ctrlEnter && !event.ctrlKey) return;
          event.preventDefault();
          if (!event.repeat && event.nativeEvent.isTrusted) void send();
        }}/>
      <button type="submit" disabled={!canSend} onKeyDown={event => {
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      }}>{t("Send comment")}</button>
    </div>
  </form>;
}
