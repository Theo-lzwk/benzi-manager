import type { KeyboardEvent, ReactNode } from "react";
import type { WorkId } from "../ipc";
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
  renderTile,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  active: number;
  setActive: (index: number) => void;
  open: (id: WorkId) => void;
  renderTile: (id: WorkId) => ReactNode;
}) {
  const { start, end, columns, reveal, attach, onScroll, height } = window;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (ids.length === 0) return;
    const current =
      active >= window.visibleStart && active < window.visibleEnd
        ? active
        : window.visibleStart;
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
      aria-activedescendant={
        active >= start && active < end ? "work-" + ids[active] : undefined
      }
    >
      <div className="virtual-space" style={{ height }}>
        {ids.slice(start, end).map((id, offset) => {
          const index = start + offset;
          const x = (index % columns) * (TILE_WIDTH + TILE_GAP);
          const y = Math.floor(index / columns) * TILE_HEIGHT;
          return (
            <div
              className="cover-tile"
              id={"work-" + id}
              key={id}
              role="option"
              aria-selected={index === active}
              aria-posinset={index + 1}
              aria-setsize={ids.length}
              style={{ transform: "translate(" + x + "px, " + y + "px)" }}
              onClick={() => {
                window.focus();
                setActive(index);
                open(id);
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
