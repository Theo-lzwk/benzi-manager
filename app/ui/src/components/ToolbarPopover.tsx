import { inOtherDialog } from "./activeLayer";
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

type IconName = React.ComponentProps<typeof Icon>["name"];

function swallowNextClick(triggerEvent: Event) {
  let cleaned = false;
  let upTimer: number | undefined;
  const pointerType =
    "pointerType" in triggerEvent
      ? String((triggerEvent as PointerEvent).pointerType)
      : "";
  const releaseDelay =
    pointerType === "touch" || pointerType === "pen" ? 350 : 0;

  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    document.removeEventListener("click", onClick, true);
    window.removeEventListener("pointerdown", onNextPointerDown, true);
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("pointercancel", onPointerCancel, true);
    window.removeEventListener("blur", onPointerCancel);
    if (upTimer !== undefined) window.clearTimeout(upTimer);
    window.clearTimeout(safetyTimer);
  };
  const onClick = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
    cleanup();
  };
  const onNextPointerDown = (event: Event) => {
    if (event === triggerEvent) return;
    cleanup();
  };
  const onPointerUp = () => {
    // 鼠标 pointerup 后紧随同步 click，用 0ms 释放；
    // 触屏/笔输入在 WebView 中可能异步经 GestureTap 派发 click，保留 350ms 宽限窗口，
    // 宽限期内一旦出现下一次新按下则立即清理，避免误吞后续点击。
    if (upTimer === undefined) {
      upTimer = window.setTimeout(cleanup, releaseDelay);
    }
  };
  const onPointerCancel = () => {
    cleanup();
  };
  const safetyTimer = window.setTimeout(cleanup, 5000);
  document.addEventListener("click", onClick, true);
  window.addEventListener("pointerdown", onNextPointerDown, true);
  window.addEventListener("pointerup", onPointerUp, true);
  window.addEventListener("pointercancel", onPointerCancel, true);
  window.addEventListener("blur", onPointerCancel);
}

export function MoreMenu({
  items,
  children,
}: {
  children?: ReactNode;
  items: {
    label: string;
    icon: IconName;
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
  ariaLabel,
  tooltip,
  className,
  trigger,
  icon,
  trailingIcon,
  children,
  menu = false,
  fitViewport = false,
  disabled = false,
  checkable = false,
  libraryTrigger = false,
  consumeEditorClick,
  onOpen,
}: {
  label: string;
  ariaLabel?: string;
  tooltip?: string;
  className?: string;
  trigger: ReactNode;
  icon?: IconName;
  trailingIcon?: IconName;
  children: (close: () => void) => ReactNode;
  menu?: boolean;
  fitViewport?: boolean;
  disabled?: boolean;
  checkable?: boolean;
  libraryTrigger?: boolean;
  // 仅编辑器浮层启用。拖出仍属于原按下，回焦后重复回车不再打开。
  consumeEditorClick?: (event: MouseEvent) => boolean;
  onOpen?: () => void;
}) {
  const [state, setState] = useState<"closed" | "open" | "restore-focus">(
    "closed",
  );
  const open = state === "open" && !disabled;
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const focusLast = useRef(false);

  function close() {
    setState("restore-focus");
  }

  if (disabled && state === "open") setState("closed");

  useEffect(() => {
    if (state === "restore-focus") button.current?.focus();
    if (!open) return;
    const focus = panel.current?.querySelector<HTMLElement>(
      "[data-popover-focus]",
    );
    const last = focusLast.current
      ? panel.current?.querySelectorAll<HTMLButtonElement>(
          '[role="menuitemradio"]:not(:disabled),[role="menuitem"]:not(:disabled)',
        )
      : undefined;
    (last?.[last.length - 1] ?? focus)?.focus();
    focusLast.current = false;

    function isOutside(target: EventTarget | null): target is Node {
      return (
        target instanceof Node &&
        !root.current?.contains(target) &&
        !inOtherDialog(target, root.current)
      );
    }

    function shouldPassThrough(target: Node) {
      return (
        target instanceof Element &&
        Boolean(
          target.closest(
            "[data-popover-trigger], .library-toolbar button, .filter-bar button, .batch-actions button",
          ),
        )
      );
    }

    function onPointerDown(event: Event) {
      const target = event.target;
      if (!isOutside(target)) return;
      if (shouldPassThrough(target)) {
        // 目标是另一菜单触发器或工具栏控制按钮：关闭当前弹层，放行一步切换/操作。
        setState("closed");
        return;
      }
      const button = "button" in event ? (event as MouseEvent).button : 0;
      if (button !== 0) {
        // 非主按键（如右键/中键）仅关闭弹层，不安装吞 click 监听，避免误吞后续点击。
        setState("closed");
        return;
      }
      // 主按键点在外部页面内容（如卡片、导航、空白区）：立即阻止底层按下并拦截当次松手的 click 穿透。
      event.preventDefault();
      event.stopPropagation();
      swallowNextClick(event);
      setState("closed");
    }

    function onClickCapture(event: MouseEvent) {
      const target = event.target;
      if (!isOutside(target)) return;
      if (consumeEditorClick?.(event)) {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      if (shouldPassThrough(target)) {
        setState("closed");
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      setState("closed");
    }

    function onFocusIn(event: Event) {
      if (isOutside(event.target)) setState("closed");
    }

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("click", onClickCapture, true);
    document.addEventListener("focusin", onFocusIn);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("click", onClickCapture, true);
      document.removeEventListener("focusin", onFocusIn);
    };
  }, [state, open, consumeEditorClick]);

  useLayoutEffect(() => {
    if (!open || !fitViewport) return;
    function position() {
      const anchor = root.current?.getBoundingClientRect();
      const popup = panel.current;
      if (!anchor || !popup) return;
      popup.style.top = "";
      popup.style.bottom = "";
      popup.style.maxHeight = "";
      const rect = popup.getBoundingClientRect();
      const width = rect.width;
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
      const viewportBottom = Math.min(
        main?.bottom ?? viewport.clientHeight,
        viewport.clientHeight,
      );
      const viewportTop = Math.max(main?.top ?? 0, 8);
      const top = rect.top;
      const spaceBelow = viewportBottom - top - 8;
      const spaceAbove = anchor.top - viewportTop - 14;
      const neededHeight = Math.min(
        popup.scrollHeight || rect.height || 180,
        240,
      );
      if (
        anchor.height > 0 &&
        spaceBelow < neededHeight &&
        spaceAbove > spaceBelow
      ) {
        popup.style.top = "auto";
        popup.style.bottom = "calc(100% + 6px)";
        popup.style.maxHeight = Math.max(120, spaceAbove) + "px";
      } else {
        popup.style.maxHeight = Math.max(120, spaceBelow) + "px";
      }
    }
    position();
    window.addEventListener("resize", position);
    return () => window.removeEventListener("resize", position);
  }, [open, fitViewport, menu]);

  const leadingIcon =
    icon ??
    (label === "排序"
      ? "sort"
      : label === "更多常用 Tag"
        ? "moreVertical"
        : undefined);
  const renderChecks = checkable || label === "排序";

  return (
    <div
      className="toolbar-popover"
      ref={root}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return;
        if (
          consumeEditorClick &&
          event.target === button.current &&
          event.repeat &&
          event.nativeEvent.keyCode !== 229 &&
          event.key === "Enter"
        ) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        if (
          !open &&
          !disabled &&
          menu &&
          (event.key === "ArrowDown" || event.key === "ArrowUp")
        ) {
          event.preventDefault();
          onOpen?.();
          focusLast.current = event.key === "ArrowUp";
          setState("open");
          return;
        }
        if (open && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          close();
          return;
        }
        if (
          menu &&
          event.key === "Enter" &&
          event.target instanceof HTMLButtonElement &&
          panel.current?.contains(event.target)
        ) {
          event.preventDefault();
          event.target.click();
          return;
        }
        if (
          !event.defaultPrevented &&
          (event.key === "ArrowDown" ||
            event.key === "ArrowUp" ||
            event.key === "Home" ||
            event.key === "End") &&
          event.target instanceof HTMLButtonElement &&
          panel.current?.contains(event.target)
        ) {
          const buttons = Array.from(
            panel.current.querySelectorAll<HTMLButtonElement>("button"),
          ).filter((item) => !item.disabled);
          const index = buttons.indexOf(event.target);
          if (index >= 0 && buttons.length > 0) {
            const next =
              event.key === "Home"
                ? 0
                : event.key === "End"
                  ? buttons.length - 1
                  : (index +
                      (event.key === "ArrowDown" ? 1 : buttons.length - 1)) %
                    buttons.length;
            buttons[next]?.focus();
            event.preventDefault();
          }
        }
      }}
    >
      <button
        ref={button}
        type="button"
        disabled={disabled}
        data-popover-trigger=""
        data-library-trigger={libraryTrigger ? "" : undefined}
        className={className}
        aria-label={
          ariaLabel ??
          (typeof trigger === "string" ? label + "：" + trigger : label)
        }
        title={tooltip ?? label}
        aria-haspopup={menu ? "menu" : "dialog"}
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => {
          if (!disabled && !open) onOpen?.();
          if (!disabled) setState(open ? "closed" : "open");
        }}
      >
        {leadingIcon && <Icon name={leadingIcon} />}
        {trigger}
        {trailingIcon && (
          <Icon name={trailingIcon} className="sort-menu-chevron" />
        )}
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
          {renderChecks
            ? Children.map(children(close), (child) => {
                if (!isValidElement(child) || child.type !== "button")
                  return child;
                const item = child as ReactElement<{
                  children: ReactNode;
                  "aria-checked"?: boolean;
                }>;
                const checked = item.props["aria-checked"] === true;
                return cloneElement(
                  item,
                  {},
                  <span className="sort-option-check" aria-hidden="true">
                    {checked && (
                      <Icon name="checkSharp" width={14} height={14} />
                    )}
                  </span>,
                  item.props.children,
                );
              })
            : children(close)}
        </div>
      )}
    </div>
  );
}
