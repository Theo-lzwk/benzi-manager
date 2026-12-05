import type { KeyboardEvent, ReactNode } from "react";
import type { WorkId } from "../ipc";
import type { MenuAnchor } from "./ContextMenu";
import type { useVirtualWindow } from "./useVirtualWindow";

export const LIST_ROW_HEIGHT = 52;
export function VirtualList({
  window,
  ids,
  active,
  setActive,
  onMenu,
  header,
  renderRow,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  active: number;
  setActive: (index: number) => void;
  onMenu: (id: WorkId, anchor: MenuAnchor) => void;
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
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))
      return;
    const row = document.getElementById("work-" + id);
    if (!row) return;
    event.preventDefault();
    event.stopPropagation();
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
      role="table"
      aria-label="作品列表"
      aria-rowcount={ids.length + 1}
    >
      <div className="work-row work-head" role="row" aria-rowindex={1}>
        {header}
      </div>
      <div
        className="virtual-scroll"
        ref={attach}
        onScroll={onScroll}
        role="rowgroup"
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
                onFocus={() => setActive(index)}
                onKeyDown={(event) => onKeyDown(event, index)}
                onContextMenu={(event) => {
                  event.preventDefault();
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
                  transform: "translateY(" + index * LIST_ROW_HEIGHT + "px)",
                }}
              >
                {renderRow(id)}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
