import {
  useEffect,
  useLayoutEffect,
  useRef,
  type MouseEvent,
  type TouchEvent,
} from "react";

const EDGE_INSET = 24;
const LOCK_DISTANCE = 10;
const SWIPE_DISTANCE = 48;
const HORIZONTAL_RATIO = 1.5;
const LONG_PRESS_MS = 450;
const CLICK_SUPPRESS_MS = 400;

// 卡片本身是 <button className="card">，允许在卡片上起滑；仅排除非卡片交互控件与弹层。
const EXCLUDED_SELECTOR =
  'input, textarea, select, a, [contenteditable="true"], [role="menu"], [role="dialog"], .segments, .favToolbar, .sort, .more, .searchField, button:not(.card)';

type GestureState = {
  active: boolean;
  identifier: number;
  startX: number;
  startY: number;
  startTime: number;
  startTarget: EventTarget | null;
  axis: "none" | "x" | "y";
  cancelled: boolean;
  longPressTimer: number | null;
};

function hasOpenOverlay() {
  const overlays = document.querySelectorAll(
    '[role="menu"], [role="dialog"], dialog[open]',
  );
  for (const el of overlays) {
    if (!el.closest("[hidden]")) return true;
  }
  return false;
}

function hasHorizontalScrollAncestor(
  target: Element,
  boundary: HTMLElement | null,
) {
  let cur: Element | null = target;
  while (cur && cur !== boundary && cur !== document.documentElement) {
    if (cur instanceof HTMLElement && cur.scrollWidth > cur.clientWidth + 2) {
      const overflowX = window.getComputedStyle(cur).overflowX;
      if (overflowX === "auto" || overflowX === "scroll") return true;
    }
    cur = cur.parentElement;
  }
  return false;
}

function findTouch(
  list: {
    length: number;
    [index: number]: { identifier: number; clientX: number; clientY: number };
  },
  identifier: number,
) {
  for (let i = 0; i < list.length; i++) {
    const item = list[i];
    if (item && item.identifier === identifier) return item;
  }
  return undefined;
}

export function useSegmentSwipe({
  enabled = true,
  segment,
  count = 3,
  onChange,
}: {
  enabled?: boolean;
  segment: number;
  count?: number;
  onChange: (nextSegment: number) => void;
}) {
  const latest = useRef({ enabled, segment, count, onChange });
  useLayoutEffect(() => {
    latest.current = { enabled, segment, count, onChange };
  });

  const gesture = useRef<GestureState>({
    active: false,
    identifier: -1,
    startX: 0,
    startY: 0,
    startTime: 0,
    startTarget: null,
    axis: "none",
    cancelled: false,
    longPressTimer: null,
  });

  const suppressUntil = useRef(0);
  const cleanupSuppress = useRef<(() => void) | null>(null);

  function clearLongPress() {
    const g = gesture.current;
    if (g.longPressTimer !== null) {
      window.clearTimeout(g.longPressTimer);
      g.longPressTimer = null;
    }
  }

  function cancelGesture() {
    clearLongPress();
    const g = gesture.current;
    g.active = false;
    g.cancelled = true;
    g.axis = "none";
    g.startTarget = null;
  }

  function clearClickSuppression() {
    suppressUntil.current = 0;
    cleanupSuppress.current?.();
    cleanupSuppress.current = null;
  }

  function armClickSuppression(startTarget: EventTarget | null) {
    clearClickSuppression();
    suppressUntil.current = Date.now() + CLICK_SUPPRESS_MS;

    const timer = window.setTimeout(clearClickSuppression, CLICK_SUPPRESS_MS);
    const startCard =
      startTarget instanceof Element ? startTarget.closest(".card") : null;
    const targetNode = startCard ?? startTarget;

    function blockTargetClick(event: Event) {
      if (Date.now() <= suppressUntil.current) {
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
      }
      clearClickSuppression();
    }
    function releaseOnNextPress() {
      clearClickSuppression();
    }

    targetNode?.addEventListener("click", blockTargetClick, true);
    window.addEventListener("pointerdown", releaseOnNextPress, true);
    window.addEventListener("touchstart", releaseOnNextPress, true);
    cleanupSuppress.current = () => {
      window.clearTimeout(timer);
      targetNode?.removeEventListener("click", blockTargetClick, true);
      window.removeEventListener("pointerdown", releaseOnNextPress, true);
      window.removeEventListener("touchstart", releaseOnNextPress, true);
    };
  }

  useEffect(() => {
    return () => {
      clearLongPress();
      clearClickSuppression();
    };
  }, []);

  useEffect(() => {
    if (!enabled) {
      const g = gesture.current;
      if (g.longPressTimer !== null) {
        window.clearTimeout(g.longPressTimer);
        g.longPressTimer = null;
      }
      g.active = false;
      g.cancelled = true;
      g.axis = "none";
      g.startTarget = null;
    }
  }, [enabled]);

  return {
    onTouchStart(e: TouchEvent<HTMLElement>) {
      clearClickSuppression();
      if (!latest.current.enabled) return;

      // 多指触控（例如双指缩放列数）立即中止手势。
      if (e.touches.length !== 1) {
        cancelGesture();
        return;
      }

      if (hasOpenOverlay()) {
        cancelGesture();
        return;
      }

      const touch = e.touches[0];
      if (!touch) return;

      // 尊重系统左右边缘返回热区（<= 24px）。
      const viewportWidth =
        window.innerWidth || document.documentElement.clientWidth || 0;
      if (
        touch.clientX <= EDGE_INSET ||
        (viewportWidth > 0 && touch.clientX >= viewportWidth - EDGE_INSET)
      ) {
        cancelGesture();
        return;
      }

      const target =
        e.target instanceof Element
          ? e.target
          : e.target instanceof Node
            ? e.target.parentElement
            : null;
      if (
        target &&
        (target.closest(EXCLUDED_SELECTOR) ||
          hasHorizontalScrollAncestor(target, e.currentTarget))
      ) {
        cancelGesture();
        return;
      }

      clearLongPress();
      const g = gesture.current;
      g.active = true;
      g.cancelled = false;
      g.identifier = touch.identifier;
      g.startX = touch.clientX;
      g.startY = touch.clientY;
      g.startTime = Date.now();
      g.startTarget = e.target;
      g.axis = "none";
      g.longPressTimer = window.setTimeout(() => {
        if (g.active && g.axis === "none") {
          g.cancelled = true;
          g.active = false;
        }
        g.longPressTimer = null;
      }, LONG_PRESS_MS);
    },

    onTouchMove(e: TouchEvent<HTMLElement>) {
      const g = gesture.current;
      if (!g.active || g.cancelled) return;

      if (
        !latest.current.enabled ||
        e.touches.length !== 1 ||
        e.defaultPrevented
      ) {
        cancelGesture();
        return;
      }

      const touch = findTouch(e.touches, g.identifier);
      if (!touch) {
        cancelGesture();
        return;
      }

      const dx = touch.clientX - g.startX;
      const dy = touch.clientY - g.startY;
      const absX = Math.abs(dx);
      const absY = Math.abs(dy);

      if (g.axis === "none") {
        if (Date.now() - g.startTime > LONG_PRESS_MS) {
          cancelGesture();
          return;
        }
        if (Math.hypot(dx, dy) >= LOCK_DISTANCE) {
          if (absY >= absX) {
            g.axis = "y";
            cancelGesture();
            return;
          }
          g.axis = "x";
          clearLongPress();
        }
      }
    },

    onTouchEnd(e: TouchEvent<HTMLElement>) {
      const g = gesture.current;
      const startTarget = g.startTarget;
      g.startTarget = null;
      clearLongPress();
      if (!g.active || g.cancelled) {
        g.active = false;
        return;
      }
      g.active = false;

      if (!latest.current.enabled || e.touches.length > 0 || hasOpenOverlay()) {
        return;
      }

      const touch =
        findTouch(e.changedTouches, g.identifier) ?? e.changedTouches[0];
      if (!touch) return;

      if (g.axis === "none" && Date.now() - g.startTime > LONG_PRESS_MS) {
        return;
      }

      const dx = touch.clientX - g.startX;
      const dy = touch.clientY - g.startY;
      const absX = Math.abs(dx);
      const absY = Math.abs(dy);

      if (
        g.axis === "y" ||
        absX <= SWIPE_DISTANCE ||
        absX <= absY * HORIZONTAL_RATIO
      ) {
        return;
      }

      // 横滑成立后拦截紧随其后的合成 click，防止手指落在卡片上误打开目标。
      armClickSuppression(startTarget);

      // 左滑（dx < 0）切下一页，右滑（dx > 0）切上一页，首尾不循环。
      const { segment: cur, count: total, onChange: commit } = latest.current;
      const next = dx < 0 ? cur + 1 : cur - 1;
      if (next >= 0 && next < total) {
        commit(next);
      }
    },

    onTouchCancel() {
      cancelGesture();
    },

    onClickCapture(e: MouseEvent<HTMLElement>) {
      if (
        Date.now() <= suppressUntil.current &&
        e.target instanceof Element &&
        e.target.closest(".card")
      ) {
        e.preventDefault();
        e.stopPropagation();
        clearClickSuppression();
      }
    },
  };
}
