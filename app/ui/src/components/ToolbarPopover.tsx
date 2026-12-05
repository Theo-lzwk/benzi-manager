import { useEffect, useId, useRef, useState, type ReactNode } from "react";

export function ToolbarPopover({
  label,
  className,
  trigger,
  children,
}: {
  label: string;
  className?: string;
  trigger: ReactNode;
  children: (close: () => void) => ReactNode;
}) {
  const [state, setState] = useState<"closed" | "open" | "restore-focus">(
    "closed",
  );
  const open = state === "open";
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();

  function close() {
    setState("restore-focus");
  }

  useEffect(() => {
    if (state === "restore-focus") button.current?.focus();
    if (state !== "open") return;
    panel.current?.querySelector<HTMLElement>("[data-popover-focus]")?.focus();
    function outside(event: Event) {
      if (event.target instanceof Node && !root.current?.contains(event.target))
        setState("closed");
    }
    document.addEventListener("click", outside);
    document.addEventListener("focusin", outside);
    return () => {
      document.removeEventListener("click", outside);
      document.removeEventListener("focusin", outside);
    };
  }, [state]);

  return (
    <div
      className="toolbar-popover"
      ref={root}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return;
        if (open && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
        if (
          !event.defaultPrevented &&
          (event.key === "ArrowDown" || event.key === "ArrowUp") &&
          event.target instanceof HTMLButtonElement &&
          panel.current?.contains(event.target)
        ) {
          const buttons = Array.from(
            panel.current.querySelectorAll<HTMLButtonElement>("button:enabled"),
          );
          const index = buttons.indexOf(event.target);
          if (index >= 0) {
            const offset = event.key === "ArrowDown" ? 1 : buttons.length - 1;
            buttons[(index + offset) % buttons.length]?.focus();
            event.preventDefault();
          }
        }
      }}
    >
      <button
        ref={button}
        type="button"
        className={className}
        aria-label={
          typeof trigger === "string" ? label + "：" + trigger : label
        }
        title={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => setState(open ? "closed" : "open")}
      >
        {trigger}
      </button>
      {open && (
        <div
          ref={panel}
          id={id}
          role="dialog"
          aria-label={label}
          className="toolbar-popover-panel"
        >
          {children(close)}
        </div>
      )}
    </div>
  );
}
