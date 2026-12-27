import { Icon } from "./Icon";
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
  shortcut?: string;
  disabled?: boolean;
  label: string;
  separator?: boolean;
  disabledReason?: string;
  checked?: boolean;
};

export type MenuAction = Entry & { run: () => void };
export type MenuItem = MenuAction | (Entry & { children: MenuAction[] });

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
    function position() {
      if (!node) return;
      const { width, height } = node.getBoundingClientRect();
      node.style.left =
        Math.max(0, Math.min(anchor.x, window.innerWidth - width)) + "px";
      node.style.top =
        Math.max(0, Math.min(anchor.y, window.innerHeight - height)) + "px";
      const sub = child.current;
      const button = expanded === undefined ? null : buttons.current[expanded];
      if (!sub || !button) return;
      const box = node.getBoundingClientRect();
      const x =
        box.right + sub.offsetWidth <= window.innerWidth
          ? box.right
          : box.left - sub.offsetWidth;
      sub.style.left = Math.max(0, x) + "px";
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
      observer.disconnect();
      window.removeEventListener("resize", position);
    };
  }, [anchor, expanded]);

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
      if (
        event.target instanceof Node &&
        (menu.current?.contains(event.target) ||
          child.current?.contains(event.target))
      )
        return;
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
  }, [anchor, onClose]);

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
          className="context-menu"
          ref={nested ? child : menu}
          onScroll={nested ? undefined : () => setExpanded(undefined)}
          role="menu"
          aria-label={name}
          onKeyDown={onKeyDown}
          onContextMenu={(event) => event.preventDefault()}
        >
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
                  item.disabledReason ? id + depth + "-" + index : undefined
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
                  <Icon name={actionIcon(item.label)} />
                )}
                {item.label}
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
