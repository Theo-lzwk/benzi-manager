import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  createContext,
  Children,
  isValidElement,
  cloneElement,
  type ReactElement,
} from "react";
import { Icon } from "./Icon";
export const LibraryExtras = createContext<{
  reset: () => void;
} | null>(null);

export function MoreMenu({
  items,
  children,
}: {
  children?: ReactNode;
  items: {
    label: string;
    icon: React.ComponentProps<typeof Icon>["name"];
    run: () => void;
    disabled?: boolean;
  }[];
}) {
  return (
    <ToolbarPopover
      label="更多"
      className="icon-button"
      trigger={<Icon name="moreVertical" />}
      menu={!children}
      fitViewport
    >
      {(close) => (
        <>
          {children}
          {items.length > 0 && (
            <div
              role={children ? "menu" : undefined}
              aria-label={children ? "操作" : undefined}
              className="more-actions"
            >
              {items.map((item, i) => (
                <button
                  type="button"
                  role="menuitem"
                  data-popover-focus={i === 0 ? "" : undefined}
                  key={item.label}
                  disabled={item.disabled}
                  onClick={() => {
                    close();
                    item.run();
                  }}
                >
                  <Icon name={item.icon} />
                  {item.label}
                </button>
              ))}
            </div>
          )}
        </>
      )}
    </ToolbarPopover>
  );
}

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
          '[role="menuitemradio"],[role="menuitem"]:not(:disabled)',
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
      const prefersRight =
        menu || anchor.left + width > viewport.clientWidth - 16;
      const desiredLeft = prefersRight ? anchor.right - width : anchor.left;
      const left = Math.max(
        16,
        Math.min(desiredLeft, viewport.clientWidth - 16 - width),
      );
      popup.style.left = left - anchor.left + "px";
      popup.style.right = "auto";
      const bottom = Math.min(
        main?.bottom ?? viewport.clientHeight,
        viewport.clientHeight,
      );
      const top = popup.getBoundingClientRect().top;
      popup.style.maxHeight = Math.max(120, bottom - top - 8) + "px";
    }
    position();
    window.addEventListener("resize", position);
    return () => window.removeEventListener("resize", position);
  }, [open, fitViewport, menu]);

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
        {label === "排序" && <Icon name="sort" />}
        {label === "更多常用标签" && <Icon name="moreVertical" />}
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
          {label === "排序"
            ? Children.map(children(close), (child) => {
                if (!isValidElement(child) || child.type !== "button")
                  return child;
                const button = child as ReactElement<{
                  children: ReactNode;
                  "aria-checked"?: boolean;
                }>;
                const checked = button.props["aria-checked"] === true;
                return cloneElement(
                  button,
                  {},
                  <span className="sort-option-check" aria-hidden="true">
                    {checked && (
                      <Icon name="checkSharp" width={14} height={14} />
                    )}
                  </span>,
                  button.props.children,
                );
              })
            : children(close)}
        </div>
      )}
    </div>
  );
}
