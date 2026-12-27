import { useCallback, useMemo, useState, type CSSProperties } from "react";
import { usePosture } from "./posture";
import { usePinchScale } from "./usePinchScale";

export type ColumnView =
  | "shelf"
  | "collectionBooks"
  | "author"
  | "favorites"
  | "series"
  | "collections"
  | "volumes";

export type ListSizeView = "shelf" | "collectionBooks" | "author";

export const LIST_SIZE_MIN = 0;
export const LIST_SIZE_MAX = 3;
export const LIST_SIZE_DEFAULT = 1;

export function readPreference(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function remember(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* 禁用存储时仅保留当前视图的选择。 */
  }
}

export function useColumns(view: ColumnView, options?: { enabled?: boolean }) {
  const inner = usePosture().startsWith("inner");
  const series = ["series", "collections", "volumes"].includes(view);
  const side = inner ? "inner" : "outer";
  const key = "mobile.columns.view." + view + "." + side;
  const legacy = "mobile.columns." + (series ? "series" : "shelf") + "." + side;
  const min = inner ? 3 : 2;
  const max = inner ? 7 : 4;
  const [counts, setCounts] = useState<Record<string, number>>({});
  const saved =
    counts[key] ?? Number(readPreference(key) ?? readPreference(legacy));
  const columns =
    Number.isInteger(saved) && saved >= min && saved <= max
      ? saved
      : (inner ? 4 : 2) + Number(series);

  const setColumns = useCallback(
    (next: number) => {
      const clamped = Math.max(min, Math.min(max, Math.round(next)));
      setCounts((prev) => ({ ...prev, [key]: clamped }));
      remember(key, String(clamped));
    },
    [key, min, max],
  );

  const cycleColumns = useCallback(() => {
    const presets = inner ? [3, 4, 5] : [2, 3, 4];
    const nextIndex = (presets.indexOf(columns) + 1) % presets.length;
    setColumns(presets[nextIndex]);
  }, [inner, columns, setColumns]);

  const pinchRef = usePinchScale({
    enabled: options?.enabled ?? true,
    value: columns,
    min,
    max,
    direction: "decreaseOnSpread",
    onChange: setColumns,
  });

  const style = useMemo<CSSProperties>(
    () => ({
      gridTemplateColumns: "repeat(" + columns + ", minmax(0, 1fr))",
    }),
    [columns],
  );

  return {
    columns,
    min,
    max,
    setColumns,
    cycleColumns,
    style,
    pinchRef,
  };
}

export function useListSize(
  view: ListSizeView,
  options?: { enabled?: boolean },
) {
  const inner = usePosture().startsWith("inner");
  const side = inner ? "inner" : "outer";
  const key = "mobile.listSize.view." + view + "." + side;
  const min = LIST_SIZE_MIN;
  const max = LIST_SIZE_MAX;
  const [sizes, setSizes] = useState<Record<string, number>>({});
  const raw = readPreference(key);
  const parsed = raw == null || raw === "" ? NaN : Number(raw);
  const saved = sizes[key] ?? parsed;
  const listSize =
    Number.isInteger(saved) && saved >= min && saved <= max
      ? saved
      : LIST_SIZE_DEFAULT;

  const setListSize = useCallback(
    (next: number) => {
      const clamped = Math.max(min, Math.min(max, Math.round(next)));
      setSizes((prev) => ({ ...prev, [key]: clamped }));
      remember(key, String(clamped));
    },
    [key, min, max],
  );

  const pinchRef = usePinchScale({
    enabled: options?.enabled ?? true,
    value: listSize,
    min,
    max,
    direction: "increaseOnSpread",
    onChange: setListSize,
  });

  return {
    listSize,
    min,
    max,
    setListSize,
    pinchRef,
  };
}
