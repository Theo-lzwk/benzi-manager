import { inOtherDialog } from "./activeLayer";
import { Icon } from "./Icon";
import {
  Fragment,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

import { Kbd } from "./Kbd";
function actionIcon(label: string) {
  if (/删除|回收站/.test(label)) return "trash";
  if (/移出|移除/.test(label)) return "minus";
  if (/封面/.test(label)) return "image";
  if (/系列/.test(label) && !label.includes("重命名")) return "series";
  if (/阅读|打开/.test(label)) return "play";
  if (/编辑|重命名/.test(label)) return "edit";
  if (/复制/.test(label)) return "copy";
  if (/上移/.test(label)) return "arrowUp";
  if (/下移/.test(label)) return "arrowDown";
  if (/Tag/.test(label)) return "tag";
  if (/目录|文件夹/.test(label)) return "folder";
  if (/更新/.test(label)) return "refresh";
  if (/资源管理器/.test(label)) return "folder";
  if (/文件/.test(label)) return "file";
  if (/收藏/.test(label)) return "heart";
  return "info";
}
type Entry = {
  group?: string;
  icon?: ComponentProps<typeof Icon>["name"];
  scope?: string;
  shortcut?: string;
  disabled?: boolean;
  label: string;
  separator?: boolean;
  disabledReason?: string;
  checked?: boolean;
};

export type MenuAction = Entry & { run: () => void };
export type MenuItem = MenuAction | (Entry & { children: MenuAction[] });

export type MenuAnchor = {
  x: number;
  y: number;
  trigger: HTMLElement | null;
  fromButton?: boolean;
};

export function buttonAnchor(trigger: HTMLElement): MenuAnchor {
  const { left, bottom } = trigger.getBoundingClientRect();
  return { x: left, y: bottom, trigger, fromButton: true };
}

export type MenuOutsidePress = (menu: HTMLElement, down: MouseEvent) => void;

// pointerdown 关闭菜单后，浏览器仍会向同一按钮派发 click。
// 拦住这一次手势，下一次按键或按下时立即解除，不改变其他菜单的行为。
function consumeFollowUp(origin: EventTarget | null) {
  const guard = new AbortController();
  function finish(event: Event) {
    guard.abort();
    if (
      (event.type === "click" || event.type === "contextmenu") &&
      origin instanceof Node &&
      event.target instanceof Node &&
      (origin.contains(event.target) || event.target.contains(origin))
    ) {
      event.preventDefault();
      event.stopPropagation();
    }
  }
  for (const type of [
    "click",
    "contextmenu",
    "pointerdown",
    "pointercancel",
    "keydown",
  ])
    document.addEventListener(type, finish, {
      capture: true,
      signal: guard.signal,
    });
}

export function ContextMenu({
  anchor,
  items,
  label,
  onClose,
  heading,
  dismissOnly = false,
  onOutsidePress,
}: {
  anchor: MenuAnchor;
  items: MenuItem[];
  label: string;
  onClose: () => void;
  heading?: ReactNode;
  /** 外点仅收起菜单，不能触发下层的按钮或导航。 */
  dismissOnly?: boolean;
  /** 外点关闭时，由调用方接续保护本次已消费的主键按下。 */
  onOutsidePress?: MenuOutsidePress;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const [active, setActive] = useState(0);
  const child = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState<number>();
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const focusChild = useRef(false);
  const id = useId();
  const parent = expanded === undefined ? undefined : items[expanded];
  function cancelHover() {
    clearTimeout(timer.current);
  }
  useEffect(() => cancelHover, []);
  useLayoutEffect(() => {
    if (focusChild.current) {
      child.current?.querySelector("button")?.focus();
      focusChild.current = false;
    }
  }, [expanded]);

  useLayoutEffect(() => {
    const node = menu.current;
    if (!node) return;
    // 阅读抽屉的毛玻璃会改变 fixed 的坐标原点。顶层浮窗始终使用视口坐标。
    if (dismissOnly) node.showPopover?.();
    function position() {
      if (!node) return;
      const { width, height } = node.getBoundingClientRect();
      const inset = dismissOnly ? 8 : 0;
      let { x, y } = anchor;
      if (dismissOnly) {
        const rect = anchor.fromButton
          ? anchor.trigger?.getBoundingClientRect()
          : undefined;
        const left = rect?.left ?? x;
        const right = rect?.right ?? x;
        const top = rect?.top ?? y;
        const bottom = rect?.bottom ?? y;
        const gap = rect ? 4 : 0;
        x = left + width + inset <= window.innerWidth ? left : right - width;
        if (bottom + gap + height + inset <= window.innerHeight)
          y = bottom + gap;
        else if (top >= height + gap + inset) y = top - height - gap;
        else {
          // 长原词撑高菜单时，优先挪到侧边，避免第二次点击触发菜单项。
          x =
            right + width + 4 + inset <= window.innerWidth
              ? right + 4
              : left - width - 4;
          y = top;
        }
      }
      node.style.left =
        Math.max(inset, Math.min(x, window.innerWidth - width - inset)) + "px";
      node.style.top =
        Math.max(inset, Math.min(y, window.innerHeight - height - inset)) +
        "px";
      const sub = child.current;
      const button = expanded === undefined ? null : buttons.current[expanded];
      if (!sub || !button) return;
      const box = node.getBoundingClientRect();
      const childX =
        box.right + sub.offsetWidth <= window.innerWidth
          ? box.right
          : box.left - sub.offsetWidth;
      sub.style.left = Math.max(0, childX) + "px";
      sub.style.top =
        Math.max(
          0,
          Math.min(
            button.getBoundingClientRect().top - 5,
            window.innerHeight - sub.offsetHeight,
          ),
        ) + "px";
    }
    position();
    const observer = new ResizeObserver(position);
    observer.observe(node);
    if (child.current) observer.observe(child.current);
    window.addEventListener("resize", position);
    return () => {
      if (dismissOnly) node.hidePopover?.();
      observer.disconnect();
      window.removeEventListener("resize", position);
    };
  }, [anchor, expanded, dismissOnly]);

  useLayoutEffect(() => {
    buttons.current[0]?.focus({ preventScroll: true });
  }, [anchor]);

  useEffect(() => {
    function outside(event: Event) {
      if (inOtherDialog(event.target, menu.current)) return;
      if (
        event instanceof MouseEvent &&
        (event.button === 3 || event.button === 4)
      )
        return;
      if (
        event.target instanceof Node &&
        (menu.current?.contains(event.target) ||
          child.current?.contains(event.target))
      )
        return;
      if (dismissOnly) {
        event.preventDefault();
        event.stopPropagation();
        if (event.type === "pointerdown") {
          consumeFollowUp(event.target);
          if (menu.current && event instanceof MouseEvent && event.button === 0)
            onOutsidePress?.(menu.current, event);
        }
        anchor.trigger?.focus({ preventScroll: true });
      }
      onClose();
    }
    function scroll(event: Event) {
      if (
        event.target instanceof Node &&
        (menu.current?.contains(event.target) ||
          child.current?.contains(event.target))
      )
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
  }, [anchor, onClose, dismissOnly, onOutsidePress]);

  function dismiss() {
    onClose();
    anchor.trigger?.focus({ preventScroll: true });
  }

  function entriesFor(target: HTMLElement) {
    return child.current?.contains(target) && parent && "children" in parent
      ? parent.children
      : items;
  }
  function clickItem(event: React.MouseEvent<HTMLButtonElement>) {
    const index = Number(event.currentTarget.value);
    const entries = entriesFor(event.currentTarget);
    choose(entries[index], index);
  }
  function choose(item: MenuItem, index: number) {
    cancelHover();
    if (item.disabled || item.disabledReason) return;
    if ("children" in item) {
      if (expanded === index) child.current?.querySelector("button")?.focus();
      else {
        focusChild.current = true;
        setExpanded(index);
      }
      return;
    }
    dismiss();
    item.run();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const nested = event.currentTarget === child.current;
    const entries = entriesFor(event.currentTarget);
    event.stopPropagation();
    cancelHover();
    const nodes = Array.from(event.currentTarget.querySelectorAll("button"));
    const current = nodes.findIndex((node) => node === document.activeElement);
    const item = entries[current];
    switch (event.key) {
      case "ArrowDown":
        nodes[(current + 1) % entries.length]?.focus();
        break;
      case "ArrowUp":
        nodes[(current + entries.length - 1) % entries.length]?.focus();
        break;
      case "Home":
        nodes[0]?.focus();
        break;
      case "End":
        nodes[entries.length - 1]?.focus();
        break;
      case "ArrowRight":
      case "Enter":
      case " ":
        event.preventDefault();
        if (item && (event.key !== "ArrowRight" || "children" in item))
          choose(item, current);
        return;
      case "ArrowLeft":
      case "Escape":
        event.preventDefault();
        if (expanded !== undefined) {
          buttons.current[expanded]?.focus();
          setExpanded(undefined);
        } else if (event.key === "Escape") dismiss();
        return;
      case "Tab":
        dismiss();
        return;
      default:
        return;
    }
    event.preventDefault();
    if (!nested) setExpanded(undefined);
  }

  const levels = [{ entries: items, name: label }];
  if (parent && "children" in parent)
    levels.push({ entries: parent.children, name: parent.label });
  return createPortal(
    levels.map(({ entries, name }, depth) => {
      const nested = depth === 1;
      return (
        <div
          key={depth}
          className={
            dismissOnly ? "context-menu context-menu-guarded" : "context-menu"
          }
          popover={
            dismissOnly &&
            !nested &&
            typeof HTMLElement.prototype.showPopover === "function"
              ? "manual"
              : undefined
          }
          ref={nested ? child : menu}
          onScroll={nested ? undefined : () => setExpanded(undefined)}
          role="menu"
          aria-label={name}
          onKeyDown={onKeyDown}
          onContextMenu={(event) => event.preventDefault()}
        >
          {!nested && heading}
          {entries.map((item, index) => (
            <Fragment key={item.label}>
              {item.separator && <hr />}
              {item.group && <small>{item.group}</small>}
              <button
                type="button"
                role={
                  item.checked === undefined ? "menuitem" : "menuitemcheckbox"
                }
                aria-checked={item.checked}
                aria-haspopup={"children" in item ? "menu" : undefined}
                aria-expanded={
                  "children" in item ? expanded === index : undefined
                }
                tabIndex={!nested && index === active ? 0 : -1}
                aria-label={item.label}
                aria-disabled={
                  item.disabled || item.disabledReason ? true : undefined
                }
                aria-describedby={
                  item.disabledReason || item.scope
                    ? id + depth + "-" + index
                    : undefined
                }
                ref={
                  nested
                    ? undefined
                    : (button) => {
                        buttons.current[index] = button;
                      }
                }
                onFocus={() => {
                  if (!nested) setActive(index);
                }}
                onMouseLeave={cancelHover}
                onMouseEnter={(event) => {
                  cancelHover();
                  event.currentTarget.focus({ preventScroll: true });
                  if (!nested)
                    timer.current = setTimeout(
                      () =>
                        setExpanded(
                          "children" in item &&
                            !item.disabled &&
                            !item.disabledReason
                            ? index
                            : undefined,
                        ),
                      150,
                    );
                }}
                value={index}
                onClick={clickItem}
              >
                {item.checked !== undefined && (
                  <span className="menu-check" aria-hidden="true">
                    {item.checked ? <Icon name="checkSharp" /> : null}
                  </span>
                )}
                {item.checked === undefined && (
                  <Icon name={item.icon ?? actionIcon(item.label)} />
                )}
                {item.label}
                {item.scope && !item.disabledReason && (
                  <span className="menu-scope" id={id + depth + "-" + index}>
                    {item.scope}
                  </span>
                )}
                {"children" in item && (
                  <span className="menu-arrow" aria-hidden="true">
                    ▸
                  </span>
                )}
                {item.shortcut && <Kbd keys={item.shortcut} />}
                {item.disabledReason && (
                  <span id={id + depth + "-" + index}>
                    {item.disabledReason}
                  </span>
                )}
              </button>
            </Fragment>
          ))}
        </div>
      );
    }),
    anchor.trigger?.closest("dialog") ?? document.body,
  );
}
