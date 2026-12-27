import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type RefCallback,
} from "react";

export const PINCH_FIRST_STEP_PX = 18;
export const PINCH_NEXT_STEP_PX = 24;
export const PINCH_REVERSE_STEP_PX = 24;
export const PINCH_CLICK_SUPPRESS_MS = 160;

const EDGE_INSET = 24;

// 允许在卡片（button.card）、标题、分组与空白内容区起手；排除搜索框、工具栏、分段栏、弹层与阅读器。
const PINCH_EXCLUDED_SELECTOR =
  'input, textarea, select, [contenteditable="true"], .searchField, [role="menu"], [role="dialog"], dialog[open], .tools, .favToolbar, .segments, .pageBar, .seriesTitle, .batch, .refreshBanner, .reader, .viewer, .canvas';

export type PinchDirection = "increaseOnSpread" | "decreaseOnSpread";

export type UsePinchScaleOptions = {
  enabled?: boolean;
  value: number;
  min: number;
  max: number;
  direction: PinchDirection;
  onChange: (next: number) => void;
};

type PinchPoint = {
  clientX: number;
  clientY: number;
  target?: EventTarget | null;
};

type TouchListLike = {
  readonly length: number;
  readonly [index: number]: PinchPoint | undefined;
};

// 防御性去重：即使外层与内层出现意外嵌套，同一原生 TouchEvent 也只会被处理一次。
const handledTouchEvents = new WeakSet<Event>();

function toElement(target: EventTarget | null | undefined): Element | null {
  if (target instanceof Element) return target;
  if (target instanceof Node) return target.parentElement;
  return null;
}

function hasOpenOverlay(): boolean {
  const overlays = document.querySelectorAll(
    '[role="menu"], [role="dialog"], dialog[open]',
  );
  for (const el of overlays) {
    if (!el.closest("[hidden]")) return true;
  }
  return false;
}

function isExcludedTarget(
  eventTarget: EventTarget | null,
  touches: TouchListLike,
): boolean {
  const first = toElement(eventTarget);
  if (first?.closest(PINCH_EXCLUDED_SELECTOR)) return true;
  for (let i = 0; i < touches.length; i++) {
    const el = toElement(touches[i]?.target);
    if (el?.closest(PINCH_EXCLUDED_SELECTOR)) return true;
  }
  return false;
}

function isSystemEdgePair(a: PinchPoint, b: PinchPoint): boolean {
  const width = window.innerWidth || document.documentElement.clientWidth || 0;
  const bothLeft = a.clientX <= EDGE_INSET && b.clientX <= EDGE_INSET;
  const bothRight =
    width > 0 &&
    a.clientX >= width - EDGE_INSET &&
    b.clientX >= width - EDGE_INSET;
  return bothLeft || bothRight;
}

function pairDistance(touches: TouchListLike): number | null {
  if (touches.length !== 2) return null;
  const a = touches[0];
  const b = touches[1];
  if (!a || !b) return null;
  return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
}

export function usePinchScale({
  enabled = true,
  value,
  min,
  max,
  direction,
  onChange,
}: UsePinchScaleOptions): RefCallback<HTMLElement> {
  const [node, setNode] = useState<HTMLElement | null>(null);
  const pinchRef = useCallback((el: HTMLElement | null) => {
    setNode(el);
  }, []);

  const latest = useRef({ enabled, value, min, max, direction, onChange });
  const state = useRef({
    active: false,
    engaged: false,
    blocked: false,
    anchor: null as number | null,
    lastDir: 0 as -1 | 0 | 1,
    currentValue: value,
    suppressUntil: 0,
  });

  useLayoutEffect(() => {
    latest.current = { enabled, value, min, max, direction, onChange };
    if (!state.current.active) {
      state.current.currentValue = value;
    }
    if (!enabled) {
      state.current.active = false;
      state.current.engaged = false;
      state.current.blocked = false;
      state.current.anchor = null;
      state.current.lastDir = 0;
      state.current.suppressUntil = 0;
    }
  });

  useEffect(() => {
    if (!node) return;
    const container = node;

    function resetAll(keepSuppression = false) {
      const s = state.current;
      s.active = false;
      s.engaged = false;
      s.blocked = false;
      s.anchor = null;
      s.lastDir = 0;
      s.currentValue = latest.current.value;
      if (!keepSuppression) s.suppressUntil = 0;
    }

    function beginPinch(e: TouchEvent, touches: TouchListLike): boolean {
      const opts = latest.current;
      const s = state.current;
      if (!opts.enabled || hasOpenOverlay()) {
        s.blocked = true;
        return false;
      }
      const a = touches[0];
      const b = touches[1];
      if (!a || !b) return false;
      if (isExcludedTarget(e.target, touches) || isSystemEdgePair(a, b)) {
        s.blocked = true;
        return false;
      }
      const dist = pairDistance(touches);
      if (dist === null) return false;
      s.active = true;
      s.engaged = true;
      s.blocked = false;
      s.anchor = dist;
      s.lastDir = 0;
      s.currentValue = opts.value;
      return true;
    }

    function onTouchStart(e: TouchEvent) {
      if (handledTouchEvents.has(e)) return;
      const touches = e.touches as unknown as TouchListLike;
      const s = state.current;

      if (!latest.current.enabled) {
        resetAll();
        return;
      }

      if (touches.length === 1) {
        if (!s.engaged) {
          s.suppressUntil = 0;
          s.blocked = isExcludedTarget(e.target, touches);
        }
        return;
      }

      if (touches.length === 2) {
        handledTouchEvents.add(e);
        if (s.blocked || isExcludedTarget(e.target, touches)) {
          s.blocked = true;
          s.active = false;
          s.anchor = null;
          return;
        }
        beginPinch(e, touches);
        return;
      }

      if (touches.length > 2) {
        handledTouchEvents.add(e);
        s.active = false;
        s.anchor = null;
        s.lastDir = 0;
      }
    }

    function onTouchMove(e: TouchEvent) {
      if (handledTouchEvents.has(e)) return;
      const touches = e.touches as unknown as TouchListLike;
      const s = state.current;
      const opts = latest.current;

      if (!opts.enabled) {
        resetAll();
        return;
      }

      if (touches.length !== 2) {
        if (s.active) {
          s.active = false;
          s.anchor = null;
          s.lastDir = 0;
        }
        return;
      }

      if (s.blocked || hasOpenOverlay()) return;

      if (!s.active) {
        if (!beginPinch(e, touches)) return;
      }

      handledTouchEvents.add(e);
      if (e.cancelable !== false) {
        e.preventDefault();
      }

      const dist = pairDistance(touches);
      if (dist === null || s.anchor === null) return;

      const delta = dist - s.anchor;
      if (delta === 0) return;

      const dir = (delta > 0 ? 1 : -1) as -1 | 1;
      const stepDelta = opts.direction === "increaseOnSpread" ? dir : -dir;
      const atBoundary =
        (stepDelta > 0 && s.currentValue >= opts.max) ||
        (stepDelta < 0 && s.currentValue <= opts.min);

      if (atBoundary) {
        // 到达边界继续同向推压时同步推进锚点，反向张开/捏合时不出现死区。
        s.anchor = dist;
        s.lastDir = dir;
        return;
      }

      const threshold =
        s.lastDir === 0
          ? PINCH_FIRST_STEP_PX
          : dir === s.lastDir
            ? PINCH_NEXT_STEP_PX
            : PINCH_REVERSE_STEP_PX;

      if (Math.abs(delta) < threshold) return;

      const nextValue = Math.max(
        opts.min,
        Math.min(opts.max, s.currentValue + stepDelta),
      );
      s.anchor = dist;
      s.lastDir = dir;
      if (nextValue !== s.currentValue) {
        s.currentValue = nextValue;
        opts.onChange(nextValue);
      }
    }

    function onTouchEnd(e: TouchEvent) {
      const touches = e.touches as unknown as TouchListLike;
      const s = state.current;
      if (s.engaged) {
        s.suppressUntil = Date.now() + PINCH_CLICK_SUPPRESS_MS;
      }
      if (touches.length < 2) {
        s.active = false;
        s.anchor = null;
        s.lastDir = 0;
      }
      if (touches.length === 0) {
        s.engaged = false;
        s.blocked = false;
        s.currentValue = latest.current.value;
      }
    }

    function onTouchCancel() {
      resetAll(false);
    }

    function onPointerDown() {
      const s = state.current;
      if (!s.engaged) {
        s.suppressUntil = 0;
      }
    }

    function onClickCapture(e: MouseEvent) {
      const s = state.current;
      if (Date.now() < s.suppressUntil) {
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
      }
    }

    container.addEventListener("touchstart", onTouchStart, { passive: true });
    container.addEventListener("touchmove", onTouchMove, { passive: false });
    container.addEventListener("touchend", onTouchEnd, { passive: true });
    container.addEventListener("touchcancel", onTouchCancel, { passive: true });
    container.addEventListener("pointerdown", onPointerDown, true);
    container.addEventListener("click", onClickCapture, true);

    return () => {
      container.removeEventListener("touchstart", onTouchStart);
      container.removeEventListener("touchmove", onTouchMove);
      container.removeEventListener("touchend", onTouchEnd);
      container.removeEventListener("touchcancel", onTouchCancel);
      container.removeEventListener("pointerdown", onPointerDown, true);
      container.removeEventListener("click", onClickCapture, true);
      resetAll(false);
    };
  }, [node]);

  return pinchRef;
}
