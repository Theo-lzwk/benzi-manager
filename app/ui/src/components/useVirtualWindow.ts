import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";

const MAX_GRID_TILES = 299;

export function useVirtualWindow(
  count: number,
  rowHeight: number,
  itemWidth?: number,
  gap = 0,
  fixedColumns?: number,
  dynamicItems?: readonly number[],
  titleMode?: string,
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

  const columnGap = gridGap(viewport.width, gap, fixedColumns);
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
      ? Math.min(columnLimit, autoColumns(viewport.width, itemWidth, gap))
      : 1);
  const rows = Math.ceil(count / columns);
  // 仅完整标题网格测量已加载行，未加载行暂用普通卡片高度估算。
  const layout = useMemo(
    () => ({ dynamicItems, columns, columnWidth, lineHeight, titleMode }),
    [dynamicItems, columns, columnWidth, lineHeight, titleMode],
  );
  const [measured, setMeasured] = useState({
    layout,
    sizes: new Map<number, number>(),
  });
  if (measured.layout !== layout) {
    const old = measured.layout;
    const sizes = new Map<number, number>();
    if (
      dynamicItems &&
      old.dynamicItems &&
      old.titleMode === titleMode &&
      old.columns === columns &&
      old.columnWidth === columnWidth &&
      old.lineHeight === lineHeight
    ) {
      let common = 0;
      while (
        common < dynamicItems.length &&
        dynamicItems[common] === old.dynamicItems[common]
      )
        common++;
      const changedRow = Math.floor(common / columns);
      for (const [row, size] of measured.sizes)
        if (row < changedRow) sizes.set(row, size);
    }
    setMeasured({ layout, sizes });
  }
  const offsets = useMemo(() => {
    if (!dynamicItems || measured.layout !== layout) return;
    const positions = new Float64Array(rows + 1);
    for (let row = 0; row < rows; row++)
      positions[row + 1] =
        positions[row] + (measured.sizes.get(row) ?? lineHeight);
    return positions;
  }, [dynamicItems, layout, measured, rows, lineHeight]);
  const rowTop = useCallback(
    (row: number) => offsets?.[row] ?? row * lineHeight,
    [offsets, lineHeight],
  );
  const measureRows = useCallback(
    (sizes: Map<number, number>) => {
      setMeasured((old) => {
        if (old.layout !== layout) return old;
        const current = old.sizes;
        if ([...sizes].every(([row, size]) => current.get(row) === size))
          return old;
        return { layout, sizes: new Map([...current, ...sizes]) };
      });
    },
    [layout],
  );
  const height = rowTop(rows);
  const top = Math.min(viewport.top, Math.max(0, height - viewport.height));
  function rowAt(y: number) {
    if (!offsets) return Math.min(rows, Math.floor(y / lineHeight));
    let low = 0,
      high = rows;
    while (low < high) {
      const mid = Math.floor((low + high + 1) / 2);
      if (rowTop(mid) <= y) low = mid;
      else high = mid - 1;
    }
    return low;
  }
  const firstRow = rowAt(top);
  const bottom = top + viewport.height;
  const last = rowAt(bottom);
  const endRow = Math.min(rows, last + Number(rowTop(last) < bottom));
  const onscreenRows = endRow - firstRow;
  // 极宽窗口优先保留可见行，再分配剩余缓冲行。
  const room = itemWidth
    ? Math.max(0, Math.floor(MAX_GRID_TILES / columns) - onscreenRows)
    : screen * 2;
  const before = Math.min(firstRow, screen, Math.floor(room / 2));
  const after = Math.min(screen, room - before);
  const start = (firstRow - before) * columns;
  const end = Math.min(count, (endRow + after) * columns);

  function reveal(index: number, trailingGap = 0) {
    const row = Math.floor(index / columns);
    const startY = rowTop(row);
    const node = ref.current;
    if (!node) return;
    const bottomAligned = rowTop(row + 1) - viewport.height;
    // 卡片已完整露出时，无需为了行间留白而移动。需要下滚时尽量保留留白。
    if (
      trailingGap &&
      startY >= node.scrollTop &&
      bottomAligned - trailingGap <= node.scrollTop
    )
      return;
    if (
      trailingGap &&
      bottomAligned > startY &&
      bottomAligned - trailingGap <= startY
    ) {
      setTop(startY);
      return;
    }
    // 行比视口高时，首尾对齐之间的滚动位置都能铺满视口。
    const minTop = Math.min(startY, bottomAligned);
    const maxTop = Math.max(startY, bottomAligned);
    const top = Math.max(minTop, Math.min(node.scrollTop, maxTop));
    if (top !== node.scrollTop) node.scrollTop = top;
    measure();
  }

  return {
    focus: () => ref.current?.focus({ preventScroll: true }),
    node,
    attach,
    onScroll,
    columns,
    columnWidth,
    columnGap,
    rowHeight: lineHeight,
    rowTop,
    rowAt,
    measureRows: dynamicItems ? measureRows : undefined,
    height,
    viewportHeight: viewport.height,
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
export function gridGap(width: number, gap: number, columns?: number) {
  return columns ? Math.min(gap, width / (columns * 2)) : gap;
}
export function autoColumns(width: number, itemWidth: number, gap: number) {
  return Math.max(1, Math.floor((width + gap) / (itemWidth + gap)));
}
