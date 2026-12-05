import {
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  type ReactNode,
  type RefObject,
} from "react";

export const fitLabels = {
  window: "适应窗口",
  width: "适应宽度",
  original: "原始大小",
} as const;

export type ReaderFit = keyof typeof fitLabels;

export function ReaderViewport({
  stage,
  fit,
  first,
  rtl,
  ready,
  move,
  children,
}: {
  stage: RefObject<HTMLDivElement | null>;
  fit: ReaderFit;
  first: number;
  rtl: boolean;
  ready: boolean;
  move: (direction: -1 | 1) => void;
  children: ReactNode;
}) {
  const drag = useRef<{
    id: number;
    x: number;
    y: number;
    left: number;
    top: number;
  }>(null);
  const wheel = useEffectEvent((event: WheelEvent) => {
    const viewport = stage.current;
    if (
      !ready ||
      !viewport ||
      !event.deltaY ||
      event.ctrlKey ||
      fit === "original"
    )
      return;
    const direction = event.deltaY > 0 ? 1 : -1;
    if (fit === "width") {
      // 解码前的占位区域不能用来判断是否滚到了页边。
      if (viewport.querySelector('.viewer-page[data-loading="true"]')) {
        event.preventDefault();
        return;
      }
      const position = viewport.scrollTop;
      const bottom = viewport.scrollHeight - viewport.clientHeight;
      if (direction < 0 ? position > 1 : position < bottom - 1) return;
    }
    event.preventDefault();
    move(direction);
  });

  useEffect(() => {
    const viewport = stage.current;
    const handleWheel = (event: WheelEvent) => wheel(event);
    viewport?.addEventListener("wheel", handleWheel, { passive: false });
    return () => viewport?.removeEventListener("wheel", handleWheel);
  }, [stage]);

  useLayoutEffect(() => {
    stage.current?.scrollTo(0, 0);
  }, [first, fit, rtl, stage]);

  function turn(direction: -1 | 1) {
    move(direction);
    stage.current?.focus({ preventScroll: true });
  }

  return (
    <div className="viewer-body">
      <div
        className={`viewer-stage viewer-fit-${fit}`}
        dir={rtl ? "rtl" : "ltr"}
        role="region"
        aria-label="阅读页面"
        tabIndex={0}
        ref={stage}
        onClick={(event) => {
          if (
            !ready ||
            fit !== "window" ||
            (event.target instanceof Element && event.target.closest("button"))
          )
            return;
          const bounds = event.currentTarget.getBoundingClientRect();
          const left = event.clientX < bounds.left + bounds.width / 2;
          turn(left === rtl ? 1 : -1);
        }}
        onPointerDown={(event) => {
          if (
            fit !== "original" ||
            event.pointerType === "touch" ||
            event.button !== 0 ||
            (event.target instanceof Element && event.target.closest("button"))
          )
            return;
          const viewport = event.currentTarget;
          drag.current = {
            id: event.pointerId,
            x: event.clientX,
            y: event.clientY,
            left: viewport.scrollLeft,
            top: viewport.scrollTop,
          };
          viewport.setPointerCapture(event.pointerId);
          viewport.focus({ preventScroll: true });
        }}
        onPointerMove={(event) => {
          const origin = drag.current;
          if (!origin || origin.id !== event.pointerId) return;
          event.currentTarget.scrollLeft =
            origin.left + origin.x - event.clientX;
          event.currentTarget.scrollTop = origin.top + origin.y - event.clientY;
        }}
        onLostPointerCapture={() => {
          drag.current = null;
        }}
      >
        {children}
      </div>
      {ready && (
        <>
          <button
            type="button"
            className="viewer-zone viewer-left"
            aria-label={rtl ? "下一页" : "上一页"}
            onClick={() => turn(rtl ? 1 : -1)}
          >
            ‹
          </button>
          <button
            type="button"
            className="viewer-zone viewer-right"
            aria-label={rtl ? "上一页" : "下一页"}
            onClick={() => turn(rtl ? -1 : 1)}
          >
            ›
          </button>
        </>
      )}
    </div>
  );
}
