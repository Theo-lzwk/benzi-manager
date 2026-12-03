import type { ReactNode } from "react";
import type { WorkId } from "../ipc";
import type { useVirtualWindow } from "./useVirtualWindow";

export const LIST_ROW_HEIGHT = 52;
export function VirtualList({
  window,
  ids,
  header,
  renderRow,
}: {
  window: ReturnType<typeof useVirtualWindow>;
  ids: WorkId[];
  header: ReactNode;
  renderRow: (id: WorkId) => ReactNode;
}) {
  const { attach, onScroll, height, start, end } = window;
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
      >
        <div className="virtual-space" style={{ height }}>
          {ids.slice(start, end).map((id, offset) => {
            const index = start + offset;
            return (
              <div
                className="work-row"
                key={id}
                role="row"
                aria-rowindex={index + 2}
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
