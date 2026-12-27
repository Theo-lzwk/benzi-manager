import {
  createElement,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type RefCallback,
} from "react";
import { Glyph } from "./Icon";

export const PULL_THRESHOLD_PX = 56;
export const PULL_MAX_PX = 112;
export const PULL_REFRESH_HOLD_PX = 48;
export const PULL_START_SLOP_PX = 8;
export const PULL_CLICK_SUPPRESS_MS = 160;

const PULL_EXCLUDED_SELECTOR =
  'input, textarea, select, [contenteditable="true"], a, button:not(.card), .searchField, [role="menu"], [role="dialog"], dialog[open], .tools, .favToolbar, .segments, .pageBar, .seriesTitle, .batch, .refreshBanner, .reader, .viewer, .canvas';

export type PullPhase = "idle" | "pulling" | "ready" | "refreshing";

export type UsePullToRefreshOptions = {
  enabled?: boolean;
  refreshing?: boolean;
  onRefresh: () => void | Promise<unknown>;
};

type TouchPointLike = {
  clientX: number;
  clientY: number;
  target?: EventTarget | null;
};

type TouchListLike = {
  readonly length: number;
  readonly [index: number]: TouchPointLike | undefined;
};

export function dampPull(dy: number): number {
  if (dy <= 0) return 0;
  return Math.min(PULL_MAX_PX, (PULL_MAX_PX * dy) / (dy + PULL_MAX_PX));
}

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
  if (first?.closest(PULL_EXCLUDED_SELECTOR)) return true;
  const point = toElement(touches[0]?.target);
  if (point?.closest(PULL_EXCLUDED_SELECTOR)) return true;
  return false;
}

function getScrollTop(container: HTMLElement): number {
  const host = container.closest<HTMLElement>(".searchLayer, main");
  if (host) return host.scrollTop;
  if (container.scrollTop > 0) return container.scrollTop;
  return document.scrollingElement?.scrollTop ?? window.scrollY ?? 0;
}

export function usePullToRefresh({
  enabled = true,
  refreshing,
  onRefresh,
}: UsePullToRefreshOptions): {
  pullRef: RefCallback<HTMLElement>;
  phase: PullPhase;
  distance: number;
} {
  const [node, setNode] = useState<HTMLElement | null>(null);
  const pullRef = useCallback((el: HTMLElement | null) => {
    setNode(el);
  }, []);

  const [rawState, setRawState] = useState<{
    phase: PullPhase;
    distance: number;
  }>({ phase: "idle", distance: 0 });

  const [prevEnabled, setPrevEnabled] = useState(enabled);
  if (prevEnabled !== enabled) {
    setPrevEnabled(enabled);
    if (!enabled && (rawState.phase !== "idle" || rawState.distance !== 0)) {
      setRawState({ phase: "idle", distance: 0 });
    }
  }

  const [prevRefreshing, setPrevRefreshing] = useState(refreshing);
  if (prevRefreshing !== refreshing) {
    setPrevRefreshing(refreshing);
    if (
      prevRefreshing === true &&
      refreshing === false &&
      rawState.phase === "refreshing"
    ) {
      setRawState({ phase: "idle", distance: 0 });
    }
  }

  const latest = useRef({ enabled, refreshing, onRefresh });
  const gesture = useRef({
    tracking: false,
    engaged: false,
    blocked: false,
    startX: 0,
    startY: 0,
    phase: "idle" as PullPhase,
    distance: 0,
    suppressUntil: 0,
    refreshToken: 0,
    sawBusy: false,
    settleTimer: undefined as number | undefined,
  });

  useLayoutEffect(() => {
    latest.current = { enabled, refreshing, onRefresh };
    const g = gesture.current;
    if (refreshing === true && g.phase === "refreshing") {
      g.sawBusy = true;
    }
    if (!enabled) {
      g.tracking = false;
      g.engaged = false;
      g.blocked = false;
      g.phase = "idle";
      g.distance = 0;
      g.suppressUntil = 0;
      g.refreshToken++;
      g.sawBusy = false;
      if (g.settleTimer !== undefined) {
        window.clearTimeout(g.settleTimer);
        g.settleTimer = undefined;
      }
    } else if (refreshing === false && g.phase === "refreshing" && g.sawBusy) {
      g.phase = "idle";
      g.distance = 0;
      g.sawBusy = false;
    }
  });

  useEffect(() => {
    if (!node) return;
    const container = node;
    const g = gesture.current;

    function clearSettleTimer() {
      if (g.settleTimer !== undefined) {
        window.clearTimeout(g.settleTimer);
        g.settleTimer = undefined;
      }
    }

    function updateVisual(phase: PullPhase, distance: number) {
      const rounded = Math.round(distance * 10) / 10;
      if (g.phase === phase && g.distance === rounded) return;
      g.phase = phase;
      g.distance = rounded;
      setRawState({ phase, distance: rounded });
    }

    function cancelPull(blockUntilLift = false, suppressClick = false) {
      const wasEngaged = g.engaged;
      g.tracking = false;
      g.engaged = false;
      g.blocked = blockUntilLift;
      if (wasEngaged && suppressClick) {
        g.suppressUntil = Date.now() + PULL_CLICK_SUPPRESS_MS;
      }
      if (g.phase === "pulling" || g.phase === "ready") {
        updateVisual("idle", 0);
      }
    }

    function onTouchStart(e: TouchEvent) {
      const touches = e.touches as unknown as TouchListLike;
      const g = gesture.current;
      const opts = latest.current;

      if (!opts.enabled) {
        cancelPull(true);
        return;
      }

      if (touches.length >= 2) {
        cancelPull(true, true);
        return;
      }

      if (touches.length !== 1) return;

      if (
        opts.refreshing === true ||
        g.phase === "refreshing" ||
        hasOpenOverlay() ||
        isExcludedTarget(e.target, touches) ||
        getScrollTop(container) > 0
      ) {
        g.tracking = false;
        g.engaged = false;
        g.blocked = true;
        return;
      }

      const pt = touches[0];
      if (!pt) return;
      g.tracking = true;
      g.engaged = false;
      g.blocked = false;
      g.startX = pt.clientX;
      g.startY = pt.clientY;
    }

    function onTouchMove(e: TouchEvent) {
      const touches = e.touches as unknown as TouchListLike;
      const g = gesture.current;
      const opts = latest.current;

      if (!opts.enabled) {
        cancelPull(true);
        return;
      }

      if (touches.length >= 2) {
        cancelPull(true, true);
        return;
      }

      if (g.blocked || !g.tracking || touches.length !== 1) return;

      if (opts.refreshing === true || hasOpenOverlay()) {
        cancelPull(true);
        return;
      }

      if (getScrollTop(container) > 0) {
        cancelPull(true);
        return;
      }

      const pt = touches[0];
      if (!pt) return;

      const dx = pt.clientX - g.startX;
      const dy = pt.clientY - g.startY;

      if (!g.engaged) {
        if (dy < -4) {
          g.tracking = false;
          g.blocked = true;
          return;
        }
        if (Math.hypot(dx, dy) < PULL_START_SLOP_PX) return;
        if (dy <= 0 || dy <= Math.abs(dx) * 1.2) {
          g.tracking = false;
          g.blocked = true;
          return;
        }
        g.engaged = true;
      }

      if (dy <= 0) {
        updateVisual("idle", 0);
        return;
      }

      if (e.cancelable !== false) {
        e.preventDefault();
      }

      const distance = dampPull(dy);
      const nextPhase: PullPhase =
        distance >= PULL_THRESHOLD_PX ? "ready" : "pulling";
      updateVisual(nextPhase, distance);
    }

    function finishTouch(cancelled: boolean) {
      const g = gesture.current;
      const opts = latest.current;

      const wasEngaged = g.engaged;
      const wasReady = g.phase === "ready";
      g.tracking = false;
      g.engaged = false;
      g.blocked = false;

      if (wasEngaged) {
        g.suppressUntil = Date.now() + PULL_CLICK_SUPPRESS_MS;
      }

      if (cancelled || !wasReady || !opts.enabled || opts.refreshing === true) {
        if (g.phase === "pulling" || g.phase === "ready") {
          updateVisual("idle", 0);
        }
        return;
      }

      clearSettleTimer();
      const token = ++g.refreshToken;
      g.sawBusy = false;
      updateVisual("refreshing", PULL_REFRESH_HOLD_PX);

      const controlled = opts.refreshing !== undefined;
      let result: unknown;
      try {
        result = opts.onRefresh();
      } catch {
        updateVisual("idle", 0);
        return;
      }

      void Promise.resolve(result).finally(() => {
        if (g.refreshToken !== token) return;
        if (!controlled) {
          updateVisual("idle", 0);
          return;
        }
        clearSettleTimer();
        g.settleTimer = window.setTimeout(() => {
          g.settleTimer = undefined;
          if (
            g.refreshToken === token &&
            !latest.current.refreshing &&
            !g.sawBusy
          ) {
            updateVisual("idle", 0);
          }
        }, 0);
      });
    }

    function onTouchEnd(e: TouchEvent) {
      const touches = e.touches as unknown as TouchListLike;
      if (touches.length > 0) {
        if (touches.length >= 2) cancelPull(true, true);
        return;
      }
      finishTouch(false);
    }

    function onTouchCancel() {
      finishTouch(true);
    }

    function onPointerDown() {
      if (!gesture.current.engaged && !gesture.current.blocked) {
        gesture.current.suppressUntil = 0;
      }
    }

    function onClickCapture(e: MouseEvent) {
      if (Date.now() < gesture.current.suppressUntil) {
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
      clearSettleTimer();
      g.tracking = false;
      g.engaged = false;
      g.blocked = false;
      g.phase = "idle";
      g.distance = 0;
      g.suppressUntil = 0;
      g.refreshToken++;
      g.sawBusy = false;
    };
  }, [node]);

  return {
    pullRef,
    phase: enabled ? rawState.phase : "idle",
    distance: enabled ? rawState.distance : 0,
  };
}

export function PullRefreshIndicator({
  phase,
  distance,
  refreshingLabel = "正在刷新…",
}: {
  phase: PullPhase;
  distance: number;
  refreshingLabel?: string;
}) {
  const active = phase !== "idle";
  const height =
    phase === "refreshing"
      ? PULL_REFRESH_HOLD_PX
      : active
        ? Math.max(0, distance)
        : 0;
  const progress = Math.min(1, height / PULL_THRESHOLD_PX);
  const label =
    phase === "refreshing"
      ? refreshingLabel
      : phase === "ready"
        ? "松手刷新"
        : "下拉刷新";

  const style: CSSProperties = {
    height: `${height}px`,
    opacity: active ? Math.max(0.25, progress) : 0,
  };

  return createElement(
    "div",
    {
      className: "pullRefresh",
      "data-state": phase,
      "aria-hidden": !active,
      style,
    },
    createElement(
      "div",
      { className: "pullRefreshInner" },
      createElement(
        "span",
        { className: "pullRefreshIcon", "aria-hidden": true },
        createElement(Glyph, { icon: "刷新" }),
      ),
      createElement("span", { className: "pullRefreshLabel" }, label),
    ),
  );
}
