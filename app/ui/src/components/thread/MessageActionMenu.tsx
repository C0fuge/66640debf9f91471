import { useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useLocale } from "../../i18n";

export type MessageMenuItem = {
  label: string;
  select: () => void;
  disabled?: boolean;
  checked?: boolean;
  destructive?: boolean;
};

export type MessageMenuOrigin = {
  anchor: HTMLButtonElement;
  pointer?: { x: number; y: number };
  last?: boolean;
};

const viewportInset = 8;

export function MessageActionMenu({ id, origin, items, close }: {
  id: string;
  origin: MessageMenuOrigin;
  items: MessageMenuItem[];
  close: () => void;
}) {
  const { t } = useLocale();
  const menu = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const root = menu.current!;
    const { anchor, pointer, last } = origin;
    const history = anchor.closest<HTMLElement>(".thread-scroll");
    const scrollTop = history?.scrollTop;
    const box = anchor.getBoundingClientRect();
    const menuBox = root.getBoundingClientRect();
    const width = document.documentElement.clientWidth;
    const height = document.documentElement.clientHeight;
    const left = pointer?.x ?? box.right - menuBox.width;
    const below = pointer?.y ?? box.bottom + 4;
    const above = (pointer?.y ?? box.top - 4) - menuBox.height;
    const top = below + menuBox.height <= height - viewportInset ? below : above;
    root.style.left = Math.max(viewportInset, Math.min(left, width - menuBox.width - viewportInset)) + "px";
    root.style.top = Math.max(viewportInset, Math.min(top, height - menuBox.height - viewportInset)) + "px";
    const item = (last ? root.lastElementChild : root.firstElementChild) as HTMLElement | null;
    item?.focus();

    function outside(event: PointerEvent) {
      const target = event.target as Node;
      if (!root.contains(target) && !anchor.contains(target)) close();
    }
    function scrolled(event: Event) {
      if (root.contains(event.target as Node) || event.target === history && history?.scrollTop === scrollTop) return;
      if (root.contains(document.activeElement)) history?.focus({ preventScroll: true });
      close();
    }
    function resized() {
      if (root.contains(document.activeElement)) anchor.focus({ preventScroll: true });
      close();
    }
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("scroll", scrolled, true);
    window.addEventListener("resize", resized);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("scroll", scrolled, true);
      window.removeEventListener("resize", resized);
      window.removeEventListener("blur", close);
    };
  }, [origin, close]);

  function restoreFocus() {
    origin.anchor.focus({ preventScroll: true });
    close();
  }

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape" || event.key === "Tab") {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
      }
      restoreFocus();
      return;
    }
    const siblings = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
    const current = siblings.indexOf(document.activeElement as HTMLButtonElement);
    let next: number;
    switch (event.key) {
      case "ArrowDown": next = (current + 1) % siblings.length; break;
      case "ArrowUp": next = (current + siblings.length - 1) % siblings.length; break;
      case "Home": next = 0; break;
      case "End": next = siblings.length - 1; break;
      default: return;
    }
    event.preventDefault();
    siblings[next]?.focus();
  }

  return createPortal(<div ref={menu} id={id} role="menu" aria-label={t("Message actions")}
    className="thread-action-menu" onKeyDown={navigate} onBlur={event => {
      if (event.relatedTarget !== origin.anchor && !event.currentTarget.contains(event.relatedTarget)) close();
    }}>
    {items.map(item => <button key={item.label} type="button" tabIndex={-1}
      role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
      aria-checked={item.checked} aria-disabled={item.disabled || undefined}
      className={item.destructive ? "thread-action-destructive" : undefined} onClick={() => {
        if (item.disabled) return;
        restoreFocus();
        item.select();
      }}>{item.checked !== undefined && <span className="thread-action-check" aria-hidden="true">{item.checked ? "✓" : ""}</span>}{item.label}</button>)}
  </div>, document.body);
}
