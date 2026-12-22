import { Icon } from "./Icon";
import type { KeyboardEvent, ReactNode } from "react";
import type { WorkId } from "../ipc";
import type { MenuAnchor } from "./ContextMenu";
import type { useVirtualWindow } from "./useVirtualWindow";
import type { WorkClicks } from "./useWorkClicks";

export const LIST_ROW_HEIGHT = 52;
export function VirtualList({
  window,
  ids,
  active,
  setActive,
  clicks: work,
  selected,
  onMenu,
  gridTemplateColumns,
  minWidth,
  header,
  renderRow,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  active: number;
  setActive: (index: number) => void;
  clicks: WorkClicks;
  selected: ReadonlySet<WorkId>;
  onMenu: (id: WorkId, anchor: MenuAnchor) => void;
  gridTemplateColumns: string;
  minWidth: number;
  header: ReactNode;
  renderRow: (id: WorkId) => ReactNode;
}) {
  const { attach, onScroll, height, start, end } = window;
  const current =
    active >= window.visibleStart && active < window.visibleEnd
      ? active
      : window.visibleStart;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>, index: number) {
    const id = ids[index];
    if (id === undefined) return;
    if (event.target === event.currentTarget) {
      if (event.key === "Enter") {
        work.open(id);
        event.preventDefault();
        return;
      }
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const next = Math.min(
          ids.length - 1,
          Math.max(0, index + (event.key === "ArrowDown" ? 1 : -1)),
        );
        setActive(next);
        window.reveal(next);
        event.preventDefault();
        return;
      }
    }
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))
      return;
    const row = document.getElementById("work-" + id);
    if (!row) return;
    event.preventDefault();
    event.stopPropagation();
    work.cancel();
    setActive(index);
    const rect = row.getBoundingClientRect();
    onMenu(id, {
      x: rect.left,
      y: rect.bottom,
      trigger:
        event.target instanceof HTMLElement
          ? event.target
          : event.currentTarget,
    });
  }

  return (
    <div
      className="virtual-table"
      role="grid"
      aria-label="作品列表"
      aria-multiselectable
      aria-rowcount={ids.length + 1}
    >
      <div
        className="work-row work-head"
        role="row"
        aria-rowindex={1}
        style={{ gridTemplateColumns, minWidth }}
      >
        {header}
      </div>
      <div
        className="virtual-scroll"
        ref={attach}
        onScroll={onScroll}
        role="rowgroup"
        style={{ minWidth }}
        tabIndex={0}
        onKeyDown={(event) => onKeyDown(event, current)}
      >
        <div className="virtual-space" style={{ height }}>
          {ids.slice(start, end).map((id, offset) => {
            const index = start + offset;
            return (
              <div
                className="work-row"
                id={"work-" + id}
                key={id}
                role="row"
                aria-rowindex={index + 2}
                aria-current={index === current ? true : undefined}
                aria-selected={selected.has(id)}
                onFocus={() => setActive(index)}
                onKeyDown={(event) => onKeyDown(event, index)}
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
                onClick={(event) => {
                  if (
                    event.detail !== 0 ||
                    event.target === event.currentTarget
                  )
                    window.focus();
                  setActive(index);
                  work.click(event, id);
                }}
                onDoubleClick={(event) => work.doubleClick(event, id)}
                style={{
                  height: window.rowHeight,
                  gridTemplateColumns,
                  transform: "translateY(" + index * window.rowHeight + "px)",
                }}
              >
                {renderRow(id)}
                {selected.has(id) && (
                  <span className="selection-check" aria-hidden="true">
                    <Icon name="checkSharp" width="16" height="16">
                      <title>✓</title>
                    </Icon>
                  </span>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
