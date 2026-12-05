import { useEffect, useRef, type KeyboardEvent, type ReactNode } from "react";
import type { WorkId } from "../ipc";
import type { MenuAnchor } from "./ContextMenu";
import type { useVirtualWindow } from "./useVirtualWindow";

export const TILE_WIDTH = 180;
export const TILE_GAP = 16;
export const TILE_HEIGHT = 330;

export function VirtualGrid({
  window,
  ids,
  active,
  setActive,
  open,
  read,
  onMenu,
  renderTile,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  active: number;
  setActive: (index: number) => void;
  open: (id: WorkId) => void;
  read: (id: WorkId) => void;
  onMenu: (id: WorkId, anchor: MenuAnchor) => void;
  renderTile: (id: WorkId) => ReactNode;
}) {
  const {
    start,
    end,
    columns,
    columnWidth,
    columnGap,
    rowHeight,
    reveal,
    attach,
    onScroll,
    height,
  } = window;
  const clickTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(clickTimer.current), []);
  const current =
    active >= window.visibleStart && active < window.visibleEnd
      ? active
      : window.visibleStart;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (ids.length === 0) return;
    if (
      event.key === "ContextMenu" ||
      (event.shiftKey && event.key === "F10")
    ) {
      const tile = document.getElementById("work-" + ids[current]);
      if (!tile) return;
      event.preventDefault();
      clearTimeout(clickTimer.current);
      setActive(current);
      const rect = tile.getBoundingClientRect();
      onMenu(ids[current], {
        x: rect.left,
        y: rect.bottom,
        trigger: event.currentTarget,
      });
      return;
    }
    let next = current;
    switch (event.key) {
      case "ArrowLeft":
        next -= 1;
        break;
      case "ArrowRight":
        next += 1;
        break;
      case "ArrowUp":
        next -= columns;
        break;
      case "ArrowDown":
        next += columns;
        break;
      case "Enter":
        clearTimeout(clickTimer.current);
        open(ids[current]);
        event.preventDefault();
        return;
      default:
        return;
    }
    event.preventDefault();
    next = Math.max(0, Math.min(ids.length - 1, next));
    setActive(next);
    reveal(next);
  }

  return (
    <div
      ref={attach}
      className="virtual-scroll cover-scroll"
      onScroll={onScroll}
      role="listbox"
      aria-label="封面墙"
      tabIndex={0}
      onKeyDown={onKeyDown}
      aria-activedescendant={"work-" + ids[current]}
    >
      <div className="virtual-space" style={{ height }}>
        {ids.slice(start, end).map((id, offset) => {
          const index = start + offset;
          const x = (index % columns) * (columnWidth + columnGap);
          const y = Math.floor(index / columns) * rowHeight;
          return (
            <div
              className="cover-tile"
              id={"work-" + id}
              key={id}
              role="option"
              aria-selected={index === current}
              aria-posinset={index + 1}
              aria-setsize={ids.length}
              onContextMenu={(event) => {
                event.preventDefault();
                clearTimeout(clickTimer.current);
                window.focus();
                setActive(index);
                onMenu(id, {
                  x: event.clientX,
                  y: event.clientY,
                  trigger:
                    document.activeElement instanceof HTMLElement
                      ? document.activeElement
                      : null,
                });
              }}
              style={{
                width: columnWidth,
                height: rowHeight - TILE_GAP,
                transform: `translate(${x}px, ${y}px)`,
              }}
              onClick={(event) => {
                window.focus();
                setActive(index);
                clearTimeout(clickTimer.current);
                // 等待双击判定，避免详情弹窗拦截第二次点击。
                if (event.detail === 1) {
                  clickTimer.current = setTimeout(() => open(id), 500);
                } else if (event.detail === 0) {
                  open(id);
                }
              }}
              onDoubleClick={() => {
                clearTimeout(clickTimer.current);
                read(id);
              }}
            >
              {renderTile(id)}
            </div>
          );
        })}
      </div>
    </div>
  );
}
