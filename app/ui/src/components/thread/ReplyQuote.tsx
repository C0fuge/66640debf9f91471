import { ChevronDown, ChevronUp } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { useLocale } from "../../i18n";
import { avatarTone } from "../../preferences/theme";
import { MediaKindIcon } from "./AttachmentSummary";

type Props = {
  author: string;
  direction: "in" | "out";
  incomingAuthor: string | null;
  preview: string;
  media: string | null;
  masked: boolean;
  label: string;
  jump: () => void;
  disabled: boolean;
};

// Telegram Desktop caps the folded form at five lines.
const collapsedLines = 5;

export function ReplyQuote({ author, direction, incomingAuthor, preview, media, masked, label, jump, disabled }: Props) {
  const { t } = useLocale();
  const previewId = useId();
  const frame = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLSpanElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [overflow, setOverflow] = useState(false);
  const visibleExpanded = expanded && !masked;
  const displayedText = masked ? t("Message hidden") : preview;

  useLayoutEffect(() => {
    const node = text.current;
    if (!node) return;
    if (masked) {
      setExpanded(false);
      setOverflow(false);
      return;
    }
    const measure = () => {
      const lineHeight = Number.parseFloat(getComputedStyle(node).lineHeight);
      setOverflow(node.scrollHeight > collapsedLines * lineHeight + 1);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [displayedText, masked, visibleExpanded]);

  useEffect(() => {
    if (!visibleExpanded) return;
    // Let the virtual history row settle before bringing the extra lines into view.
    let frameId = requestAnimationFrame(() => {
      frameId = requestAnimationFrame(() => {
        const quote = frame.current;
        const history = quote?.closest<HTMLElement>(".thread-scroll");
        if (quote && history) {
          quote.scrollIntoView({ block: quote.offsetHeight > history.clientHeight ? "start" : "nearest" });
        }
      });
    });
    return () => cancelAnimationFrame(frameId);
  }, [visibleExpanded]);

  const canToggle = !masked && (overflow || visibleExpanded);
  const toggleLabel = t(visibleExpanded ? "Collapse reply quote" : "Expand reply quote");
  const tone = !masked && incomingAuthor ? avatarTone(incomingAuthor) : null;
  const colour = tone === null ? undefined : `var(--bubble-${direction}-quote-${tone}, var(--message-accent))`;
  return <div ref={frame} className="message-quote-frame" data-toggle={canToggle || undefined}
    style={colour ? { "--quote-colour": colour } as CSSProperties : undefined}>
    <button type="button" className="message-quote" title={t("Go to original message")} aria-label={label}
      disabled={disabled} onClick={jump}>
      {media && <MediaKindIcon kind={media} />}
      <div>
        <strong dir="auto">{author}</strong>
        <span ref={text} id={previewId} dir="auto" className={masked ? "streamer-mask" : undefined}
          data-expanded={visibleExpanded}>{displayedText}</span>
      </div>
    </button>
    {canToggle && <button type="button" className="message-quote-toggle" title={toggleLabel} aria-label={toggleLabel}
      aria-controls={previewId} aria-expanded={visibleExpanded} onClick={() => setExpanded(!visibleExpanded)}>
      {visibleExpanded ? <ChevronUp size={18} aria-hidden="true" /> : <ChevronDown size={18} aria-hidden="true" />}
    </button>}
  </div>;
}
