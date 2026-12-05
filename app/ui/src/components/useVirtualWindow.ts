import { useCallback, useLayoutEffect, useRef, useState } from "react";

const MAX_GRID_TILES = 299;

export function useVirtualWindow(
  count: number,
  rowHeight: number,
  itemWidth?: number,
  gap = 0,
  fixedColumns?: number,
) {
  const ref = useRef<HTMLDivElement>(null);
  const [node, setNode] = useState<HTMLDivElement | null>(null);
  const attach = useCallback((element: HTMLDivElement | null) => {
    ref.current = element;
    setNode(element);
  }, []);
  const frame = useRef<number | null>(null);
  const [viewport, setViewport] = useState({
    top: 0,
    width: 1024,
    height: 720,
  });
  const measure = useCallback(() => {
    const node = ref.current;
    if (!node) return;
    const { clientWidth: width, clientHeight: height, scrollTop: top } = node;
    if (!width || !height) return;
    setViewport((old) =>
      old.top === top && old.width === width && old.height === height
        ? old
        : { width, height, top },
    );
  }, []);

  const setTop = useCallback(
    (top: number) => {
      if (ref.current) ref.current.scrollTop = top;
      measure();
    },
    [measure],
  );

  useLayoutEffect(() => {
    if (!node) return;
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => {
      observer.disconnect();
      if (frame.current !== null) cancelAnimationFrame(frame.current);
      frame.current = null;
    };
  }, [measure, node]);

  function onScroll() {
    if (frame.current !== null) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = null;
      measure();
    });
  }

  const columnGap = fixedColumns
    ? Math.min(gap, viewport.width / (fixedColumns * 2))
    : gap;
  const columnWidth = fixedColumns
    ? (viewport.width - columnGap * (fixedColumns - 1)) / fixedColumns
    : (itemWidth ?? 0);
  // 只缩放封面，沿用原有文字区和边框高度。
  const lineHeight = fixedColumns
    ? rowHeight + (columnWidth - (itemWidth ?? 0)) * (256 / 180)
    : rowHeight;
  const screen = Math.ceil(viewport.height / lineHeight);
  // 首尾可能各占一部分，超宽窗口也要为所有可见行留足节点。
  const columnLimit = Math.max(1, Math.floor(MAX_GRID_TILES / (screen + 1)));
  const columns =
    fixedColumns ??
    (itemWidth
      ? Math.max(
          1,
          Math.min(
            columnLimit,
            Math.floor((viewport.width + gap) / (itemWidth + gap)),
          ),
        )
      : 1);
  const rows = Math.ceil(count / columns);
  const height = rows * lineHeight;
  const top = Math.min(viewport.top, Math.max(0, height - viewport.height));
  const firstRow = Math.floor(top / lineHeight);
  const endRow = Math.min(
    rows,
    Math.ceil((top + viewport.height) / lineHeight),
  );
  const onscreenRows = endRow - firstRow;
  // 极宽窗口优先保留可见行，再分配剩余缓冲行。
  const room = itemWidth
    ? Math.max(0, Math.floor(MAX_GRID_TILES / columns) - onscreenRows)
    : screen * 2;
  const before = Math.min(firstRow, screen, Math.floor(room / 2));
  const after = Math.min(screen, room - before);
  const start = (firstRow - before) * columns;
  const end = Math.min(count, (endRow + after) * columns);

  function reveal(index: number) {
    const rowTop = Math.floor(index / columns) * lineHeight;
    const node = ref.current;
    if (!node) return;
    const bottomAligned = rowTop + lineHeight - viewport.height;
    // 行比视口高时，首尾对齐之间的滚动位置都能铺满视口。
    const minTop = Math.min(rowTop, bottomAligned);
    const maxTop = Math.max(rowTop, bottomAligned);
    const top = Math.max(minTop, Math.min(node.scrollTop, maxTop));
    if (top !== node.scrollTop) node.scrollTop = top;
    measure();
  }

  return {
    focus: () => ref.current?.focus({ preventScroll: true }),
    attach,
    onScroll,
    columns,
    columnWidth,
    columnGap,
    rowHeight: lineHeight,
    height,
    top: viewport.top,
    start,
    end,
    visibleStart: firstRow * columns,
    visibleEnd: Math.min(count, endRow * columns),
    reveal,
    setTop,
    reset: () => setTop(0),
  };
}
