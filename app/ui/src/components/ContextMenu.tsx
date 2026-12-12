import {
  Fragment,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";

import { Kbd } from "./Kbd";
export type MenuItem = {
  group?: string;
  shortcut?: string;
  disabled?: boolean;
  label: string;
  run: () => void;
  disabledReason?: string;
  checked?: boolean;
};

export type MenuAnchor = { x: number; y: number; trigger: HTMLElement | null };

export function ContextMenu({
  anchor,
  items,
  label,
  onClose,
}: {
  anchor: MenuAnchor;
  items: MenuItem[];
  label: string;
  onClose: () => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const [active, setActive] = useState(0);
  const id = useId();

  useLayoutEffect(() => {
    const node = menu.current;
    if (!node) return;
    function position() {
      if (!node) return;
      const { width, height } = node.getBoundingClientRect();
      node.style.left =
        Math.max(0, Math.min(anchor.x, window.innerWidth - width)) + "px";
      node.style.top =
        Math.max(0, Math.min(anchor.y, window.innerHeight - height)) + "px";
    }
    position();
    const observer = new ResizeObserver(position);
    observer.observe(node);
    window.addEventListener("resize", position);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", position);
    };
  }, [anchor]);

  useLayoutEffect(() => {
    buttons.current[0]?.focus({ preventScroll: true });
  }, [anchor]);

  useEffect(() => {
    function outside(event: Event) {
      if (
        event instanceof MouseEvent &&
        (event.button === 3 || event.button === 4)
      )
        return;
      if (event.target instanceof Node && menu.current?.contains(event.target))
        return;
      onClose();
    }
    function scroll(event: Event) {
      if (event.target instanceof Node && menu.current?.contains(event.target))
        return;
      onClose();
      anchor.trigger?.focus({ preventScroll: true });
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("click", outside, true);
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("blur", onClose);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("click", outside, true);
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("blur", onClose);
    };
  }, [anchor, onClose]);

  function dismiss() {
    onClose();
    anchor.trigger?.focus({ preventScroll: true });
  }

  function choose(item: MenuItem | undefined) {
    if (!item || item.disabled || item.disabledReason) return;
    dismiss();
    item.run();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    switch (event.key) {
      case "ArrowDown":
        buttons.current[(active + 1) % items.length]?.focus();
        break;
      case "ArrowUp":
        buttons.current[(active + items.length - 1) % items.length]?.focus();
        break;
      case "Home":
        buttons.current[0]?.focus();
        break;
      case "End":
        buttons.current[items.length - 1]?.focus();
        break;
      case "Enter":
        choose(items[active]);
        break;
      case "Escape":
        dismiss();
        break;
      case "Tab":
        dismiss();
        return;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  return createPortal(
    <div
      className="context-menu"
      ref={menu}
      role="menu"
      aria-label={label}
      onKeyDown={onKeyDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      {items.map((item, index) => (
        <Fragment key={item.label}>
          {item.group && <small>{item.group}</small>}
          <button
            type="button"
            role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
            aria-checked={item.checked}
            tabIndex={index === active ? 0 : -1}
            aria-label={item.label}
            aria-disabled={
              item.disabled || item.disabledReason ? true : undefined
            }
            aria-describedby={item.disabledReason ? id + index : undefined}
            ref={(button) => {
              buttons.current[index] = button;
            }}
            onFocus={() => setActive(index)}
            onClick={() => choose(item)}
          >
            {item.checked !== undefined && (
              <span className="menu-check" aria-hidden="true">
                {item.checked ? "✓" : ""}
              </span>
            )}
            {item.label}
            {item.shortcut && <Kbd keys={item.shortcut} />}
            {item.disabledReason && (
              <span id={id + index}>{item.disabledReason}</span>
            )}
          </button>
        </Fragment>
      ))}
    </div>,
    anchor.trigger?.closest("dialog") ?? document.body,
  );
}
