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
  zoom,
  rotate,
  onToggleFullscreen,
  onZoom,
  move,
  children,
}: {
  stage: RefObject<HTMLDivElement | null>;
  fit: ReaderFit;
  first: number;
  rtl: boolean;
  ready: boolean;
  zoom?: number;
  rotate: number;
  onToggleFullscreen?: () => void;
  onZoom: (step: number) => void;
  move: (direction: -1 | 1) => void;
  children: ReactNode;
}) {
  const moved = useRef(false);
  const drag = useRef<{
    id: number;
    x: number;
    y: number;
    left: number;
    top: number;
  }>(null);
  const wheel = useEffectEvent((event: WheelEvent) => {
    const viewport = stage.current;
    if (!ready || !viewport || !event.deltaY) return;
    if (event.ctrlKey) {
      event.preventDefault();
      onZoom(event.deltaY > 0 ? -1 : 1);
      return;
    }
    if (!zoom && fit === "original") return;
    const direction = event.deltaY > 0 ? 1 : -1;
    if (zoom || fit === "width") {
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

  // 外框参与滚动布局，内层围绕中心旋转，避免负坐标区域无法滚到。
  useLayoutEffect(() => {
    const el = stage.current!;
    const layout = () => layoutSpread(el, rotate, fit, zoom);
    const resize = new ResizeObserver(layout);
    resize.observe(el);
    const spread = el.querySelector(".viewer-spread");
    if (spread) resize.observe(spread);
    layout();
    return () => resize.disconnect();
  }, [fit, zoom, rotate, stage, first, ready, children]);

  function turn(direction: -1 | 1) {
    move(direction);
    stage.current?.focus({ preventScroll: true });
  }

  return (
    <div className="viewer-body">
      <div
        className={`viewer-stage viewer-fit-${zoom ? "manual" : fit}`}
        dir={rtl ? "rtl" : "ltr"}
        role="region"
        aria-label="阅读页面"
        tabIndex={0}
        ref={stage}
        onLoadCapture={() => {
          if (stage.current) layoutSpread(stage.current, rotate, fit, zoom);
        }}
        onMouseDown={(event) => {
          if (
            event.button !== 1 ||
            (event.target instanceof Element &&
              event.target.closest(
                "button, input, select, textarea, a, [role='menu'], .viewer-popover",
              ))
          )
            return;
          event.preventDefault();
          if (
            ready &&
            !document.querySelector("dialog[open] dialog[open], .context-menu")
          )
            onToggleFullscreen?.();
        }}
        onClick={(event) => {
          if (
            !ready ||
            moved.current ||
            (!zoom && fit !== "window") ||
            (event.target instanceof Element && event.target.closest("button"))
          )
            return;
          const bounds = event.currentTarget.getBoundingClientRect();
          const left = event.clientX < bounds.left + bounds.width / 2;
          turn(left === rtl ? 1 : -1);
        }}
        onPointerDown={(event) => {
          moved.current = false;
          if (
            (!zoom && fit !== "original") ||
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
          if (
            Math.hypot(origin.x - event.clientX, origin.y - event.clientY) > 3
          )
            moved.current = true;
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
    </div>
  );
}

function layoutSpread(
  el: HTMLElement,
  rotate: number,
  fit: ReaderFit,
  zoom?: number,
) {
  const spread = el.querySelector<HTMLElement>(".viewer-spread");
  const frame = spread?.parentElement;
  if (!spread || !frame) return;
  const images = Array.from(spread.querySelectorAll("img"));
  const normalize =
    images.length === 2 &&
    (fit !== "original" || !!zoom) &&
    images.every((image) => image.naturalWidth > 0 && image.naturalHeight > 0);
  const target = normalize
    ? Math.max(...images.map((image) => image.naturalHeight))
    : 0;
  for (const image of images) {
    image.style.width = target
      ? (image.naturalWidth * target) / image.naturalHeight + "px"
      : "";
    image.style.height = target ? target + "px" : "";
  }
  const width = spread.offsetWidth,
    height = spread.offsetHeight;
  if (!width || !height || !el.clientWidth || !el.clientHeight) return;
  const [w, h] = rotate % 180 ? [height, width] : [width, height];
  const scale = zoom
    ? zoom / 100
    : fit === "original"
      ? 1
      : fit === "width"
        ? el.clientWidth / w
        : Math.min(el.clientWidth / w, el.clientHeight / h);
  el.dataset.scale = String(scale * 100);
  frame.style.width = Math.ceil(w * scale) + "px";
  frame.style.height = Math.ceil(h * scale) + "px";
  spread.style.transform =
    "translate(-50%, -50%) rotate(" + rotate + "deg) scale(" + scale + ")";
}
