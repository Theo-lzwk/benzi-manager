import { Icon } from "./Icon";
import { useLayoutEffect, useRef } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import type { WorkId } from "../ipc";
import type { MenuAnchor } from "./ContextMenu";
import type { useVirtualWindow } from "./useVirtualWindow";
import type { WorkClicks } from "./useWorkClicks";

export const TILE_WIDTH = 180;
export const TILE_GAP = 16;
export const TILE_HEIGHT = 330;

export function VirtualGrid({
  window,
  ids,
  active,
  setActive,
  clicks: work,
  selected,
  selectMode = false,
  cardVersion,
  onMenu,
  renderTile,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  active: number;
  setActive: (index: number) => void;
  clicks: WorkClicks;
  selected: ReadonlySet<WorkId>;
  selectMode?: boolean;
  cardVersion?: number;
  onMenu: (id: WorkId, anchor: MenuAnchor) => void;
  renderTile: (id: WorkId) => ReactNode;
}) {
  const {
    start,
    end,
    columns,
    columnWidth,
    columnGap,
    rowTop,
    measureRows,
    reveal,
    attach,
    onScroll,
    height,
  } = window;
  const space = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = space.current;
    if (!container || !measureRows) return;
    const tiles = container.querySelectorAll<HTMLElement>(".tile-content");
    function resize() {
      const sizes = new Map<number, number>();
      tiles.forEach((tile, i) => {
        // 测量独立的自然内容高度，不能让父行的写回高度参与下一次测量。
        const label = tile.querySelector<HTMLElement>(".tile-label");
        if (!label) return;
        const cover = tile.querySelector(".cover-image");
        const title = label.querySelector(".tile-title");
        const meta = label.querySelector(".tile-meta");
        if (!cover || !title || !meta) return;
        const style = getComputedStyle(label);
        const h =
          cover.getBoundingClientRect().height +
          title.getBoundingClientRect().height +
          meta.getBoundingClientRect().height +
          (parseFloat(style.paddingTop) || 0) +
          (parseFloat(style.paddingBottom) || 0);
        if (!h) return;
        const row = Math.floor((start + i) / columns);
        sizes.set(
          row,
          Math.max(sizes.get(row) ?? 0, Math.ceil(h) + 2 + TILE_GAP),
        );
      });
      if (sizes.size) measureRows?.(sizes);
    }
    const observer = new ResizeObserver(resize);
    tiles.forEach((tile) => {
      observer.observe(tile);
      const title = tile.querySelector(".tile-title");
      if (title) observer.observe(title);
      tile
        .querySelectorAll(".cover-image,.tile-meta")
        .forEach((node) => observer.observe(node));
    });
    return () => observer.disconnect();
  }, [start, end, columns, measureRows, ids, cardVersion]);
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
      work.cancel();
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
        work.open(ids[current]);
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
      data-select-mode={selectMode}
      onScroll={onScroll}
      role="listbox"
      aria-label="封面墙"
      aria-multiselectable
      tabIndex={0}
      onKeyDown={onKeyDown}
      aria-activedescendant={"work-" + ids[current]}
    >
      <div ref={space} className="virtual-space" style={{ height }}>
        {ids.slice(start, end).map((id, offset) => {
          const index = start + offset;
          const x = (index % columns) * (columnWidth + columnGap);
          const row = Math.floor(index / columns);
          const y = rowTop(row);
          return (
            <div
              className="cover-tile"
              id={"work-" + id}
              key={id}
              role="option"
              aria-selected={selected.has(id)}
              data-active={index === current}
              aria-posinset={index + 1}
              aria-setsize={ids.length}
              onMouseDown={(event) => {
                if (event.button === 2) event.preventDefault();
              }}
              onContextMenu={(event) => {
                event.preventDefault();
                work.cancel();
                window.focus();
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
                height: rowTop(row + 1) - y - TILE_GAP,
                transform: `translate(${x}px, ${y}px)`,
              }}
              onClick={(event) => {
                window.focus();
                setActive(index);
                work.click(event, id);
              }}
              onDoubleClick={(event) => work.doubleClick(event, id)}
            >
              {measureRows ? (
                <div className="tile-content">{renderTile(id)}</div>
              ) : (
                renderTile(id)
              )}
              {(selectMode || selected.has(id)) && (
                <span className="selection-check" aria-hidden="true">
                  {selected.has(id) ? (
                    <Icon name="checkSharp" width="16" height="16">
                      <title>✓</title>
                    </Icon>
                  ) : null}
                </span>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
