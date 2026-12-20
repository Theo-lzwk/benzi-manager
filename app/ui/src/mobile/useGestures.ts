import {
  useRef,
  useState,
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
export function useGestures(tap: (ratio: number) => void) {
  const [view, set] = useState(origin);
  const [moving, move] = useState(false);
  const points = useRef(new Map<number, Point>());
  const base = useRef({ ...origin, size: 0 });
  const initial = useRef(origin);
  const dragged = useRef(false);
  const timer = useRef<number | undefined>(undefined);
  const tapRef = useRef(tap);
  useLayoutEffect(() => {
    tapRef.current = tap;
  }, [tap]);
  useEffect(() => () => window.clearTimeout(timer.current), []);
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
    if (dragged.current || e.type !== "pointerup") {
      cancelTap();
      return;
    }
    if (timer.current !== undefined) {
      cancelTap();
      set(view.scale > 1.02 ? origin : { ...origin, scale: 2 });
    } else {
      const box = e.currentTarget.getBoundingClientRect();
      const ratio = (e.clientX - box.left) / (box.width || window.innerWidth);
      timer.current = window.setTimeout(() => {
        timer.current = undefined;
        if (view.scale <= 1.02 || (ratio >= 0.3 && ratio <= 0.7))
          tapRef.current(ratio);
      }, 240);
    }
  }
  return {
    style: {
      transform: `translate3d(${view.x}px,${view.y}px,0) scale(${view.scale})`,
      transition: moving ? "none" : "transform .2s ease",
    },
    handlers: {
      onPointerDown(e: PointerEvent<HTMLDivElement>) {
        e.currentTarget.setPointerCapture?.(e.pointerId);
        points.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        dragged.current = points.current.size > 1;
        if (dragged.current) cancelTap();
        begin();
      },
      onPointerMove(e: PointerEvent<HTMLDivElement>) {
        if (!points.current.has(e.pointerId)) return;
        points.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
        const a = base.current,
          b = measure(points.current);
        if (!dragged.current && distance(a, b) < 8) return;
        dragged.current = true;
        cancelTap();
        move(true);
        const scale = Math.max(
          1,
          Math.min(3.5, a.size ? (a.scale * b.size) / a.size : a.scale),
        );
        const clamp = (n: number, size: number) =>
          Math.sign(n) * Math.min(Math.abs(n), (size * (scale - 1)) / 2);
        set({
          scale,
          x: clamp(initial.current.x + b.x - a.x, e.currentTarget.clientWidth),
          y: clamp(initial.current.y + b.y - a.y, e.currentTarget.clientHeight),
        });
      },
      onPointerUp: finish,
      onPointerCancel: finish,
      onLostPointerCapture: finish,
    },
  };
}
