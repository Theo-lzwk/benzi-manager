import { useLayoutEffect, useRef, type ReactNode } from "react";
import { Kbd } from "../../components/Kbd";
export function Hint({ text, keys }: { text: string; keys?: string }) {
  return (
    <span className="viewer-hint" aria-hidden="true">
      {text}
      {keys && <Kbd keys={keys} />}
    </span>
  );
}

export function Menu({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(
    () =>
      ref.current
        ?.querySelector<HTMLButtonElement>("button:not([disabled])")
        ?.focus(),
    [],
  );
  return (
    <div
      ref={ref}
      role="menu"
      className="viewer-menu viewer-glass"
      onKeyDown={(e) => {
        const buttons = Array.from(
          e.currentTarget.querySelectorAll<HTMLButtonElement>(
            "button:not([disabled])",
          ),
        );
        const current = buttons.findIndex(
          (node) => node === document.activeElement,
        );
        const index =
          e.key === "ArrowDown"
            ? current + 1
            : e.key === "ArrowUp"
              ? current - 1
              : e.key === "Home"
                ? 0
                : e.key === "End"
                  ? buttons.length - 1
                  : null;
        if (index !== null) {
          e.preventDefault();
          e.stopPropagation();
          buttons[(index + buttons.length) % buttons.length]?.focus();
        }
      }}
    >
      {children}
    </div>
  );
}
