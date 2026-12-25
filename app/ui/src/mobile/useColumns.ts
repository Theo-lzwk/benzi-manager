import { useRef, useState, type TouchEvent } from "react";
import { usePosture } from "./posture";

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
export function useColumns(
  view:
    | "shelf"
    | "collectionBooks"
    | "author"
    | "favorites"
    | "series"
    | "collections"
    | "volumes",
) {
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
  function save(n: number) {
    setCounts((prev) => ({ ...prev, [key]: n }));
    remember(key, String(n));
  }
  const anchor = useRef<number | null>(null);
  function distance(e: TouchEvent) {
    const [a, b] = Array.from(e.touches);
    return e.touches.length === 2
      ? Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY)
      : null;
  }
  function reset() {
    anchor.current = null;
  }
  function cycleColumns() {
    const presets = inner ? [3, 4, 5] : [2, 3, 4];
    const nextIndex = (presets.indexOf(columns) + 1) % presets.length;
    const n = presets[nextIndex];
    save(n);
  }
  return {
    columns,
    cycleColumns,
    style: {
      touchAction: "pan-y",
      gridTemplateColumns: "repeat(" + columns + ", minmax(0, 1fr))",
    },
    onTouchStart(e: TouchEvent) {
      anchor.current = distance(e);
    },
    onTouchEnd: reset,
    onTouchCancel: reset,
    onTouchMove(e: TouchEvent) {
      const next = distance(e);
      if (next === null || anchor.current === null) return;
      const delta = next - anchor.current;
      if (Math.abs(delta) < 28) return;
      anchor.current = next;
      const n = Math.max(min, Math.min(max, columns - Math.sign(delta)));
      save(n);
    },
  };
}
