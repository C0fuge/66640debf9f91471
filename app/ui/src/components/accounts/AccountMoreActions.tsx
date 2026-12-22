import { Children, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Ellipsis } from "lucide-react";
import { useLocale } from "../../i18n";

export function AccountMoreActions({ children }: { children: ReactNode }) {
  const { t } = useLocale();
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const hasItems = Children.toArray(children).length > 0;

  useEffect(() => {
    if (!hasItems) setOpen(false);
  }, [hasItems]);
  useLayoutEffect(() => {
    const panel = list.current;
    const button = trigger.current;
    if (!open || !panel || !button) return;
    const inset = 8;
    const gap = 6;
    const place = () => {
      const anchor = button.getBoundingClientRect();
      const size = panel.getBoundingClientRect();
      panel.style.left = Math.min(anchor.right + gap, Math.max(inset, document.documentElement.clientWidth - size.width - inset)) + "px";
      panel.style.top = Math.max(inset, Math.min(anchor.top, document.documentElement.clientHeight - size.height - inset)) + "px";
    };
    place();
    (panel.querySelector<HTMLButtonElement>("button:not(:disabled)") ?? panel).focus({ preventScroll: true });
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !panel?.contains(event.target) && !button?.contains(event.target)) setOpen(false);
    }
    function scrolled(event: Event) {
      if (event.target instanceof Node && event.target.contains(button)) place();
    }
    window.addEventListener("resize", place);
    document.addEventListener("scroll", scrolled, true);
    document.addEventListener("pointerdown", outside, true);
    return () => {
      window.removeEventListener("resize", place);
      document.removeEventListener("scroll", scrolled, true);
      document.removeEventListener("pointerdown", outside, true);
    };
  }, [open]);

  if (!hasItems) return null;
  const title = t("More account actions");
  const closeAndFocus = () => {
    trigger.current?.focus({ preventScroll: true });
    setOpen(false);
  };
  return <>
    <button type="button" ref={trigger} aria-label={title} title={title}
      aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => setOpen(value => !value)}>
      <Ellipsis size={18} aria-hidden="true" />{t("More")}
    </button>
    {open && createPortal(
      <div ref={list} tabIndex={-1} id={id} className="account-more-actions" role="group" aria-label={title}
        onKeyDown={event => {
          if (event.key !== "Escape") return;
          event.stopPropagation();
          closeAndFocus();
        }}
        onBlur={event => {
          if (event.relatedTarget !== trigger.current && !event.currentTarget.contains(event.relatedTarget)) setOpen(false);
        }}
        onClick={event => {
          if (event.target instanceof Element && event.target.closest("button:enabled")) closeAndFocus();
        }}>
        {children}
      </div>,
      document.body,
    )}
  </>;
}
