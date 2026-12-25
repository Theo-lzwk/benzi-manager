import {
  useRef,
  useState,
  useCallback,
  useEffect,
  useLayoutEffect,
  type PointerEvent,
} from "react";
type Point = { x: number; y: number };
const origin = { x: 0, y: 0, scale: 1 };
const distance = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);
function measure(points: Map<number, Point>) {
  const [a, b = a] = points.values();
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, size: distance(a, b) };
}
export function useGestures(
  tap: (ratio: number) => void,
  swipe?: (right: boolean) => void,
) {
  const [view, set] = useState(origin);
  const [moving, move] = useState(false);
  const points = useRef(new Map<number, Point>());
  const controls = useRef(new Set<number>());
  const base = useRef({ ...origin, size: 0 });
  const initial = useRef(origin);
  const started = useRef(0);
  const dragged = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  const lastRatio = useRef(0);
  const resetView = useCallback(() => {
    points.current.clear();
    // 新帧直接以原始比例显示，避免继承上一帧的缩放动画。
    move(true);
    set(origin);
  }, []);
  const tapRef = useRef(tap);
  useLayoutEffect(() => {
    tapRef.current = tap;
  }, [tap]);
  // 工具栏或遮罩接管触摸时，丢弃画布尚未提交的轻触和滑动。
  useEffect(() => {
    const active = points.current;
    function cancelGesture() {
      cancelTap();
      active.clear();
      move(false);
    }
    function intercept(e: globalThis.PointerEvent) {
      if (e.target instanceof Element && e.target.closest(".canvas")) return;
      controls.current.add(e.pointerId);
      cancelGesture();
    }
    function release(e: globalThis.PointerEvent) {
      controls.current.delete(e.pointerId);
    }
    function interrupt() {
      controls.current.clear();
      cancelGesture();
    }
    function visibility() {
      if (document.hidden) interrupt();
    }
    window.addEventListener("pointerdown", intercept, true);
    window.addEventListener("pointerup", release, true);
    window.addEventListener("pointercancel", release, true);
    window.addEventListener("blur", interrupt);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      window.removeEventListener("pointerdown", intercept, true);
      window.removeEventListener("pointerup", release, true);
      window.removeEventListener("pointercancel", release, true);
      window.removeEventListener("blur", interrupt);
      document.removeEventListener("visibilitychange", visibility);
      cancelTap();
    };
  }, []);
  function cancelTap() {
    window.clearTimeout(timer.current);
    timer.current = undefined;
  }
  function begin() {
    base.current = { ...measure(points.current), scale: view.scale };
    initial.current = view;
  }
  function finish(e: PointerEvent<HTMLDivElement>) {
    if (!points.current.delete(e.pointerId)) return;
    if (points.current.size) {
      begin();
      return;
    }
    move(false);
    if (dragged.current) {
      const scale = view.scale < 1.06 ? 1 : view.scale;
      const bound = (v: number, size: number) =>
        Math.sign(v) * Math.min(Math.abs(v), (size * (scale - 1)) / 2);
      set({
        scale,
        x: bound(view.x, e.currentTarget.clientWidth),
        y: bound(view.y, e.currentTarget.clientHeight),
      });
    }
    const dx = e.clientX - base.current.x,
      dy = e.clientY - base.current.y;
    if (
      e.type === "pointerup" &&
      started.current >= 0 &&
      view.scale <= 1.02 &&
      Math.abs(dx) > Math.abs(dy) * 1.4 &&
      (Math.abs(dx) >= 48 ||
        (Math.abs(dx) >= 22 &&
          Math.abs(dx) >= 0.55 * (e.timeStamp - started.current)))
    ) {
      cancelTap();
      swipe?.(dx > 0);
      return;
    }
    if (Math.hypot(dx, dy) >= 8 || dragged.current || e.type !== "pointerup") {
      cancelTap();
      return;
    }
    const box = e.currentTarget.getBoundingClientRect();
    const ratio = (e.clientX - box.left) / (box.width || window.innerWidth);
    if (view.scale > 1.02 && (ratio < 0.3 || ratio > 0.7)) return;
    // 仅保留短暂的捏合判定窗口。快速连点时先提交前一次轻触。
    if (timer.current !== undefined) {
      cancelTap();
      tapRef.current(lastRatio.current);
    }
    lastRatio.current = ratio;
    timer.current = window.setTimeout(() => {
      timer.current = undefined;
      tapRef.current(ratio);
    }, 60);
  }
  return {
    resetView,
    style: {
      transform: `translate3d(${view.x}px,${view.y}px,0) scale(${view.scale})`,
      transition: moving
        ? "none"
        : "transform 220ms cubic-bezier(0.22, 1, 0.36, 1)",
    },
    handlers: {
      onPointerDown(e: PointerEvent<HTMLDivElement>) {
        if (controls.current.size) return;
        e.currentTarget.setPointerCapture?.(e.pointerId);
        points.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        dragged.current = points.current.size > 1;
        started.current =
          dragged.current || view.scale > 1.02 ? -1 : e.timeStamp;
        if (dragged.current) cancelTap();
        begin();
      },
      onPointerMove(e: PointerEvent<HTMLDivElement>) {
        if (!points.current.has(e.pointerId)) return;
        points.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const a = base.current,
          b = measure(points.current);
        if (!dragged.current && distance(a, b) < 8) return;
        // 未放大且单指滑动时，禁止拖动图片产生晃动，仅在抬手时触发干脆翻页。
        if (points.current.size === 1 && view.scale <= 1.02) {
          cancelTap();
          return;
        }
        dragged.current = true;
        cancelTap();
        move(true);
        const scale = Math.max(
          0.88,
          Math.min(3.5, a.size ? (a.scale * b.size) / a.size : a.scale),
        );
        const clamp = (n: number, size: number) => {
          const limit = (size * Math.max(0, scale - 1)) / 2;
          return (
            Math.sign(n) *
            (Math.min(Math.abs(n), limit) +
              Math.max(0, Math.abs(n) - limit) * 0.18)
          );
        };
        const box = e.currentTarget.getBoundingClientRect();
        const pan = (start: number, from: number, to: number, center: number) =>
          start + to - from + (from - center - start) * (1 - scale / a.scale);
        set({
          scale,
          x: clamp(
            pan(initial.current.x, a.x, b.x, box.left + box.width / 2),
            e.currentTarget.clientWidth,
          ),
          y: clamp(
            pan(initial.current.y, a.y, b.y, box.top + box.height / 2),
            e.currentTarget.clientHeight,
          ),
        });
      },
      onPointerUp: finish,
      onPointerCancel: finish,
      onLostPointerCapture: finish,
    },
  };
}
