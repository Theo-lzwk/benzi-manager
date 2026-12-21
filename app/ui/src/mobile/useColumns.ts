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
export function useColumns(series = false) {
  const inner = usePosture().startsWith("inner");
  function key(wide: boolean) {
    return (
      "mobile.columns." +
      (series ? "series" : "shelf") +
      (wide ? ".inner" : ".outer")
    );
  }
  function count(wide: boolean) {
    const saved = Number(readPreference(key(wide)));
    return Number.isInteger(saved) &&
      saved >= (wide ? 3 : 2) &&
      saved <= (wide ? 7 : 4)
      ? saved
      : (wide ? 4 : 2) + Number(series);
  }
  const [outerCount, setOuter] = useState(() => count(false));
  const [innerCount, setInner] = useState(() => count(true));
  const anchor = useRef<number | null>(null);
  const columns = inner ? innerCount : outerCount;
  function distance(e: TouchEvent) {
    const [a, b] = Array.from(e.touches);
    return e.touches.length === 2
      ? Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY)
      : null;
  }
  function reset() {
    anchor.current = null;
  }
  return {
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
      if (Math.abs(delta) < 45) return;
      anchor.current = next;
      const n = Math.max(
        inner ? 3 : 2,
        Math.min(inner ? 7 : 4, columns - Math.sign(delta)),
      );
      (inner ? setInner : setOuter)(n);
      remember(key(inner), String(n));
    },
  };
}
