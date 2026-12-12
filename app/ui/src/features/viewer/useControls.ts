import { useEffect, useState, useRef, type MouseEvent } from "react";

export type Edge = "top" | "bottom" | "left" | "right";
const edges: Edge[] = ["top", "bottom", "left", "right"];
export function useControls(pinned: boolean) {
  const [intro, setIntro] = useState(true);
  const [pointer, setPointer] = useState<Edge[]>([]);
  const [visible, setVisible] = useState<Edge[]>([]);
  const [moving, setMoving] = useState(true);
  const [focused, setFocused] = useState<Edge>();
  const [dragging, setDragging] = useState(false);
  const wakeTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const cursor = useRef<ReturnType<typeof setTimeout>>(undefined);
  const timers = useRef(new Map<Edge, ReturnType<typeof setTimeout>>());
  const active = useRef<Edge[]>([]);
  useEffect(() => {
    const initial = setTimeout(() => setIntro(false), 2000);
    const pending = timers.current;
    cursor.current = setTimeout(() => setMoving(false), 1000);
    return () => {
      clearTimeout(initial);
      clearTimeout(wakeTimer.current);
      clearTimeout(cursor.current);
      pending.forEach(clearTimeout);
    };
  }, []);
  function hover(next: Edge[]) {
    for (const edge of edges) {
      if (next.includes(edge) === active.current.includes(edge)) continue;
      clearTimeout(timers.current.get(edge));
      if (next.includes(edge))
        setVisible((old) => (old.includes(edge) ? old : [...old, edge]));
      else
        timers.current.set(
          edge,
          setTimeout(
            () => setVisible((old) => old.filter((item) => item !== edge)),
            600,
          ),
        );
    }
    if (next.join() !== active.current.join()) {
      active.current = next;
      setPointer(next);
    }
  }
  function move(event: MouseEvent<HTMLElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    const next: Edge[] = [];
    const top =
      event.currentTarget.querySelector<HTMLElement>(".viewer-toolbar");
    if (event.clientY - box.top < Math.max(48, top?.offsetHeight ?? 0))
      next.push("top");
    if (box.bottom - event.clientY <= 80) next.push("bottom");
    if (event.clientX - box.left < 64) next.push("left");
    if (box.right - event.clientX <= 64) next.push("right");
    hover(next);
    clearTimeout(cursor.current);
    setMoving(true);
    cursor.current = setTimeout(() => setMoving(false), 1000);
  }
  function reset() {
    setIntro(false);
    hover([]);
    setVisible([]);
    setMoving(false);
  }
  function control(edge: Edge, open = false) {
    const hidden = !(
      pinned ||
      intro ||
      open ||
      focused === edge ||
      visible.includes(edge) ||
      (edge === "bottom" && dragging)
    );
    return {
      "data-hidden": hidden,
      "data-edge": edge,
      onFocus: () => setFocused(edge),
      onBlur: () => setFocused(undefined),
    };
  }
  return {
    control,
    move,
    reset,
    leave: () => hover([]),
    setDragging,
    cursorHidden: !moving && !pointer.length && !dragging,
    wake: () => {
      setIntro(true);
      clearTimeout(wakeTimer.current);
      wakeTimer.current = setTimeout(() => setIntro(false), 600);
    },
  };
}
