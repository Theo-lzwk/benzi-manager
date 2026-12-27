import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Glyph } from "./Icon";
import { useBackLayer, useDismissibleMenu, type BackLayer } from "./shared";

export type MobileSortOption<T extends string> = {
  value: T;
  label: string;
  disabled?: boolean;
};

export function MobileSortMenu<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  active = true,
  align = "left",
  backLayer = "drawer",
}: {
  label: string;
  value: T;
  options: readonly MobileSortOption<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
  active?: boolean;
  align?: "left" | "right";
  backLayer?: BackLayer;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const focusLast = useRef(false);
  const menuId = useId();

  const shown = open && !disabled && active;

  function close(restoreFocus = false) {
    setOpen(false);
    if (restoreFocus) triggerRef.current?.focus();
  }

  if ((disabled || !active) && open) setOpen(false);

  useBackLayer(backLayer, shown ? () => close(true) : undefined);
  useDismissibleMenu(shown, rootRef, close);

  useEffect(() => {
    if (!shown) return;
    const items = Array.from(
      panelRef.current?.querySelectorAll<HTMLButtonElement>(
        '[role="menuitemradio"]:not(:disabled)',
      ) ?? [],
    );
    if (!items.length) return;
    const target = focusLast.current
      ? items[items.length - 1]
      : (items.find((el) => el.getAttribute("aria-checked") === "true") ??
        items[0]);
    focusLast.current = false;
    target?.focus();
  }, [shown]);

  useLayoutEffect(() => {
    if (!shown) return;
    function position() {
      const anchor = rootRef.current?.getBoundingClientRect();
      const popup = panelRef.current;
      if (!anchor || !popup) return;
      popup.style.left = "";
      popup.style.right = "";
      popup.style.top = "";
      popup.style.bottom = "";
      popup.style.maxHeight = "";

      const rect = popup.getBoundingClientRect();
      const width = rect.width || 156;
      const vw = window.innerWidth || document.documentElement.clientWidth;
      const vh = window.innerHeight || document.documentElement.clientHeight;
      const desiredLeft =
        align === "right" ? anchor.right - width : anchor.left;
      const clampedLeft = Math.max(8, Math.min(desiredLeft, vw - 8 - width));
      popup.style.left = clampedLeft - anchor.left + "px";
      popup.style.right = "auto";

      const spaceBelow = vh - anchor.bottom - 16;
      const spaceAbove = anchor.top - 16;
      const needed = Math.min(popup.scrollHeight || rect.height || 180, 260);
      if (spaceBelow < needed && spaceAbove > spaceBelow) {
        popup.style.top = "auto";
        popup.style.bottom = "calc(100% + 6px)";
        popup.style.maxHeight =
          Math.max(120, Math.min(spaceAbove, vh * 0.65)) + "px";
      } else {
        popup.style.top = "calc(100% + 6px)";
        popup.style.bottom = "auto";
        popup.style.maxHeight =
          Math.max(120, Math.min(spaceBelow, vh * 0.65)) + "px";
      }
    }
    position();
    window.addEventListener("resize", position);
    return () => window.removeEventListener("resize", position);
  }, [shown, align]);

  const current = options.find((item) => item.value === value) ?? options[0];

  function handleKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (disabled) return;
    if (!shown && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      focusLast.current = event.key === "ArrowUp";
      setOpen(true);
      return;
    }
    if (!shown) return;
    if (
      (event.key === "Enter" || event.key === " ") &&
      event.target instanceof HTMLButtonElement &&
      panelRef.current?.contains(event.target)
    ) {
      event.preventDefault();
      event.target.click();
      return;
    }
    if (
      (event.key === "ArrowDown" ||
        event.key === "ArrowUp" ||
        event.key === "Home" ||
        event.key === "End") &&
      event.target instanceof HTMLButtonElement &&
      panelRef.current?.contains(event.target)
    ) {
      const items = Array.from(
        panelRef.current.querySelectorAll<HTMLButtonElement>(
          '[role="menuitemradio"]:not(:disabled)',
        ),
      );
      const index = items.indexOf(event.target);
      if (index >= 0 && items.length > 0) {
        const next =
          event.key === "Home"
            ? 0
            : event.key === "End"
              ? items.length - 1
              : (index + (event.key === "ArrowDown" ? 1 : items.length - 1)) %
                items.length;
        items[next]?.focus();
        event.preventDefault();
      }
    }
  }

  return (
    <div className="sort" ref={rootRef} onKeyDown={handleKeyDown}>
      <button
        ref={triggerRef}
        type="button"
        disabled={disabled}
        data-mobile-menu-trigger=""
        aria-label={label}
        aria-expanded={shown}
        aria-haspopup="menu"
        aria-controls={shown ? menuId : undefined}
        onClick={() => {
          if (!disabled) setOpen((v) => !v);
        }}
      >
        <span className="sortLabel">{current?.label ?? ""}</span>
        <span className="sortChevron" aria-hidden="true">
          <Glyph icon="展开" />
        </span>
      </button>
      {shown && (
        <div ref={panelRef} id={menuId} role="menu" aria-label={label}>
          {options.map((option) => {
            const checked = option.value === value;
            return (
              <button
                key={option.value}
                type="button"
                role="menuitemradio"
                aria-checked={checked}
                disabled={option.disabled}
                tabIndex={-1}
                onClick={() => {
                  close(true);
                  if (option.value !== value) onChange(option.value);
                }}
              >
                <span>{option.label}</span>
                <span className="sortCheck" aria-hidden="true">
                  {checked && <Glyph icon="勾选" />}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
