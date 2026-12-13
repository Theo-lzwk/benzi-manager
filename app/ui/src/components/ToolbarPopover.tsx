import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";

export function ToolbarPopover({
  label,
  tooltip,
  className,
  trigger,
  children,
  menu = false,
  fitViewport = false,
}: {
  label: string;
  tooltip?: string;
  className?: string;
  trigger: ReactNode;
  children: (close: () => void) => ReactNode;
  menu?: boolean;
  fitViewport?: boolean;
}) {
  const [state, setState] = useState<"closed" | "open" | "restore-focus">(
    "closed",
  );
  const open = state === "open";
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const focusLast = useRef(false);

  function close() {
    setState("restore-focus");
  }

  useEffect(() => {
    if (state === "restore-focus") button.current?.focus();
    if (state !== "open") return;
    const focus = panel.current?.querySelector<HTMLElement>(
      "[data-popover-focus]",
    );
    const last = focusLast.current
      ? panel.current?.querySelectorAll<HTMLButtonElement>(
          '[role="menuitemradio"]',
        )
      : undefined;
    (last?.[last.length - 1] ?? focus)?.focus();
    focusLast.current = false;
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

  useLayoutEffect(() => {
    if (!open || !fitViewport) return;
    function position() {
      const anchor = root.current?.getBoundingClientRect();
      const popup = panel.current;
      if (!anchor || !popup) return;
      const width = popup.getBoundingClientRect().width;
      const viewport = document.documentElement;
      const main = popup.closest("main")?.getBoundingClientRect();
      const left = Math.max(
        16,
        Math.min(anchor.left, viewport.clientWidth - 16 - width),
      );
      popup.style.left = left - anchor.left + "px";
      const bottom = Math.min(
        main?.bottom ?? viewport.clientHeight,
        viewport.clientHeight,
      );
      const top = popup.getBoundingClientRect().top;
      popup.style.maxHeight = Math.max(0, bottom - top - 8) + "px";
    }
    position();
    window.addEventListener("resize", position);
    return () => window.removeEventListener("resize", position);
  }, [open, fitViewport]);

  return (
    <div
      className="toolbar-popover"
      ref={root}
      onBlur={(event) => {
        if (menu && open && !event.currentTarget.contains(event.relatedTarget))
          setState("closed");
      }}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return;
        if (
          !open &&
          menu &&
          (event.key === "ArrowDown" || event.key === "ArrowUp")
        ) {
          event.preventDefault();
          focusLast.current = event.key === "ArrowUp";
          setState("open");
        }
        if (open && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
        if (
          menu &&
          event.key === "Enter" &&
          event.target instanceof HTMLButtonElement &&
          panel.current?.contains(event.target)
        ) {
          event.preventDefault();
          event.target.click();
        }
        if (
          !event.defaultPrevented &&
          (event.key === "ArrowDown" || event.key === "ArrowUp") &&
          event.target instanceof HTMLButtonElement &&
          panel.current?.contains(event.target)
        ) {
          const buttons = Array.from(
            panel.current.querySelectorAll<HTMLButtonElement>("button"),
          ).filter((item) => !item.disabled);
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
        title={tooltip ?? label}
        aria-haspopup={menu ? "menu" : "dialog"}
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
          role={menu ? "menu" : "dialog"}
          aria-label={label}
          className={
            "toolbar-popover-panel" +
            (fitViewport ? " viewport-popover-panel" : "")
          }
        >
          {children(close)}
        </div>
      )}
    </div>
  );
}
