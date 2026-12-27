import { createElement, useCallback, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  createEvent,
  fireEvent,
  render,
} from "@testing-library/react";
import {
  PULL_CLICK_SUPPRESS_MS,
  PULL_MAX_PX,
  PULL_REFRESH_HOLD_PX,
  PULL_THRESHOLD_PX,
  PullRefreshIndicator,
  dampPull,
  usePullToRefresh,
} from "./usePullToRefresh";
import { PINCH_FIRST_STEP_PX, usePinchScale } from "./usePinchScale";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function touchPoint(
  clientX: number,
  clientY: number,
  target?: Element,
  identifier = 1,
) {
  return { identifier, clientX, clientY, target };
}

function dispatchTouch(
  el: Element,
  type: "touchstart" | "touchmove" | "touchend" | "touchcancel",
  touches: Array<{
    identifier?: number;
    clientX: number;
    clientY: number;
    target?: Element;
  }>,
  changedTouches = touches,
) {
  const ev = createEvent(
    type,
    el,
    { bubbles: true, cancelable: true },
    { EventType: "Event" },
  );
  Object.defineProperty(ev, "touches", { value: touches });
  Object.defineProperty(ev, "changedTouches", { value: changedTouches });
  fireEvent(el, ev);
  return ev;
}

function Harness({
  enabled = true,
  pinchEnabled = enabled,
  refreshing,
  refreshingLabel,
  onRefresh = vi.fn(),
  onCardClick = vi.fn(),
  onPinchChange = vi.fn(),
  showMenu = false,
  showDialog = false,
  openNativeDialog = false,
}: {
  enabled?: boolean;
  pinchEnabled?: boolean;
  refreshing?: boolean;
  refreshingLabel?: string;
  onRefresh?: () => void | Promise<unknown>;
  onCardClick?: () => void;
  onPinchChange?: (next: number) => void;
  showMenu?: boolean;
  showDialog?: boolean;
  openNativeDialog?: boolean;
}) {
  const [cols, setCols] = useState(2);
  const { pullRef, phase, distance } = usePullToRefresh({
    enabled,
    refreshing,
    onRefresh,
  });
  const pinchRef = usePinchScale({
    enabled: pinchEnabled,
    value: cols,
    min: 1,
    max: 4,
    direction: "decreaseOnSpread",
    onChange(next) {
      setCols(next);
      onPinchChange(next);
    },
  });
  const bindArea = useCallback(
    (el: HTMLElement | null) => {
      pinchRef(el);
      pullRef(el);
    },
    [pinchRef, pullRef],
  );

  return createElement(
    "main",
    { "data-testid": "scroll-main" },
    showMenu && createElement("div", { role: "menu" }, "菜单"),
    showDialog && createElement("div", { role: "dialog" }, "弹层"),
    openNativeDialog && createElement("dialog", { open: true }, "原生弹层"),
    createElement("div", { "data-testid": "phase" }, phase),
    createElement("div", { "data-testid": "distance" }, String(distance)),
    createElement("div", { "data-testid": "cols" }, String(cols)),
    createElement(
      "div",
      { ref: bindArea, "data-testid": "area" },
      createElement(PullRefreshIndicator, {
        phase,
        distance,
        refreshingLabel,
      }),
      createElement("input", { "data-testid": "text-input" }),
      createElement(
        "button",
        { type: "button", "data-testid": "control-btn" },
        "控件按钮",
      ),
      createElement(
        "button",
        {
          type: "button",
          className: "card",
          "data-testid": "work-card",
          onClick: onCardClick,
        },
        "合成作品",
      ),
    ),
  );
}

describe("usePullToRefresh", () => {
  it("dampPull 单调递增、斜率不超过 1、准确映射松手阈值且不超出上限", () => {
    expect(dampPull(-10)).toBe(0);
    expect(dampPull(0)).toBe(0);
    const d1 = dampPull(30);
    const d2 = dampPull(80);
    const d3 = dampPull(112);
    const d4 = dampPull(400);
    expect(d1).toBeGreaterThan(0);
    expect(d1).toBeLessThanOrEqual(30);
    expect(d2).toBeGreaterThan(d1);
    expect(d2).toBeLessThan(PULL_THRESHOLD_PX);
    expect(d3).toBeGreaterThanOrEqual(PULL_THRESHOLD_PX);
    expect(d4).toBeGreaterThan(d3);
    expect(d4).toBeLessThanOrEqual(PULL_MAX_PX);
  });

  it("顶部单指下拉未达阈值、上推取消与 touchcancel 均不发请求并复位", () => {
    const onRefresh = vi.fn();
    const { getByTestId } = render(createElement(Harness, { onRefresh }));
    const area = getByTestId("area");
    const card = getByTestId("work-card");

    // 1) 未达阈值松手 -> 回弹不触发
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(122, 160, card)]);
    expect(getByTestId("phase").textContent).toBe("pulling");
    expect(area.querySelector(".pullRefreshLabel")?.textContent).toBe(
      "下拉刷新",
    );
    dispatchTouch(area, "touchend", [], [touchPoint(122, 160, card)]);
    expect(onRefresh).not.toHaveBeenCalled();
    expect(getByTestId("phase").textContent).toBe("idle");
    expect(getByTestId("distance").textContent).toBe("0");

    // 2) 拉过阈值后又上推回起点 -> 取消不触发
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 240, card)]);
    expect(getByTestId("phase").textContent).toBe("ready");
    dispatchTouch(area, "touchmove", [touchPoint(120, 90, card)]);
    expect(getByTestId("phase").textContent).toBe("idle");
    dispatchTouch(area, "touchend", [], [touchPoint(120, 90, card)]);
    expect(onRefresh).not.toHaveBeenCalled();

    // 3) 拉过阈值后发生 touchcancel -> 复位不触发
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 240, card)]);
    expect(getByTestId("phase").textContent).toBe("ready");
    dispatchTouch(area, "touchcancel", [], [touchPoint(120, 240, card)]);
    expect(onRefresh).not.toHaveBeenCalled();
    expect(getByTestId("phase").textContent).toBe("idle");
  });

  it("顶部单指下拉达阈值后切换「松手刷新」，释放触发刷新并在完成后平滑回弹且抑制卡片误点", async () => {
    vi.useFakeTimers();
    let resolveRefresh!: () => void;
    const onRefresh = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveRefresh = resolve;
        }),
    );
    const onCardClick = vi.fn();
    const { getByTestId } = render(
      createElement(Harness, {
        onRefresh,
        onCardClick,
        refreshingLabel: "扫描中…",
      }),
    );
    const area = getByTestId("area");
    const card = getByTestId("work-card");

    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    const moveEv = dispatchTouch(area, "touchmove", [
      touchPoint(124, 240, card),
    ]);
    expect(moveEv.defaultPrevented).toBe(true);
    expect(getByTestId("phase").textContent).toBe("ready");
    expect(area.querySelector(".pullRefreshLabel")?.textContent).toBe(
      "松手刷新",
    );

    dispatchTouch(area, "touchend", [], [touchPoint(124, 240, card)]);
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(getByTestId("phase").textContent).toBe("refreshing");
    expect(Number(getByTestId("distance").textContent)).toBe(
      PULL_REFRESH_HOLD_PX,
    );
    expect(area.querySelector(".pullRefreshLabel")?.textContent).toBe(
      "扫描中…",
    );

    // 紧随松手的合成点击会被抑制，不误开卡片
    fireEvent.click(card);
    expect(onCardClick).not.toHaveBeenCalled();

    // 刷新完成后回弹归位
    await act(async () => {
      resolveRefresh();
      await Promise.resolve();
    });
    expect(getByTestId("phase").textContent).toBe("idle");
    expect(getByTestId("distance").textContent).toBe("0");

    // 超过抑制窗口后卡片正常可点
    vi.advanceTimersByTime(PULL_CLICK_SUPPRESS_MS + 20);
    fireEvent.click(card);
    expect(onCardClick).toHaveBeenCalledTimes(1);
  });

  it("非顶部 scrollTop > 0、横向滑动主导、弹层打开与输入框/普通按钮起手均不触发下拉", () => {
    const onRefresh = vi.fn();
    const { getByTestId, rerender } = render(
      createElement(Harness, { onRefresh }),
    );
    const main = getByTestId("scroll-main");
    const area = getByTestId("area");
    const card = getByTestId("work-card");

    // 1) 非顶部 scrollTop > 0
    main.scrollTop = 48;
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 260, card)]);
    expect(getByTestId("phase").textContent).toBe("idle");
    dispatchTouch(area, "touchend", [], [touchPoint(120, 260, card)]);
    expect(onRefresh).not.toHaveBeenCalled();
    main.scrollTop = 0;

    // 2) 横向位移主导不进入下拉
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(190, 130, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(200, 260, card)]);
    expect(getByTestId("phase").textContent).toBe("idle");
    dispatchTouch(area, "touchend", [], [touchPoint(200, 260, card)]);
    expect(onRefresh).not.toHaveBeenCalled();

    // 3) 起手于输入框或普通控件按钮
    for (const target of [
      getByTestId("text-input"),
      getByTestId("control-btn"),
    ]) {
      dispatchTouch(area, "touchstart", [touchPoint(120, 100, target)]);
      dispatchTouch(area, "touchmove", [touchPoint(120, 260, target)]);
      expect(getByTestId("phase").textContent).toBe("idle");
      dispatchTouch(area, "touchend", [], [touchPoint(120, 260, target)]);
    }
    expect(onRefresh).not.toHaveBeenCalled();

    // 4) 弹层/菜单打开时屏蔽
    for (const overlayProps of [
      { showMenu: true },
      { showDialog: true },
      { openNativeDialog: true },
    ]) {
      rerender(createElement(Harness, { onRefresh, ...overlayProps }));
      dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
      dispatchTouch(area, "touchmove", [touchPoint(120, 260, card)]);
      expect(getByTestId("phase").textContent).toBe("idle");
      dispatchTouch(area, "touchend", [], [touchPoint(120, 260, card)]);
    }
    expect(onRefresh).not.toHaveBeenCalled();
  });

  it("第二指按下立即取消下拉并回弹，彻底让位给双指缩放，且已进入下拉后被多指取消仍自洽抑制误点", () => {
    vi.useFakeTimers();
    const onRefresh = vi.fn();
    const onCardClick = vi.fn();
    const onPinchChange = vi.fn();
    const { getByTestId, rerender } = render(
      createElement(Harness, {
        pinchEnabled: false,
        onRefresh,
        onCardClick,
        onPinchChange,
      }),
    );
    const area = getByTestId("area");
    const card = getByTestId("work-card");

    // 1) 脱离 pinch/外壳时：单指先向下拉进入下拉态，第二指按下取消下拉后直接松手，仍应自洽抑制紧随的卡片误点
    dispatchTouch(area, "touchstart", [touchPoint(80, 100, card, 1)]);
    dispatchTouch(area, "touchmove", [touchPoint(80, 230, card, 1)]);
    expect(getByTestId("phase").textContent).toBe("ready");

    const cancelWithSecond = [
      touchPoint(80, 230, card, 1),
      touchPoint(160, 230, getByTestId("control-btn"), 2),
    ];
    dispatchTouch(area, "touchstart", cancelWithSecond, [cancelWithSecond[1]]);
    expect(getByTestId("phase").textContent).toBe("idle");
    expect(getByTestId("distance").textContent).toBe("0");
    dispatchTouch(area, "touchend", [], cancelWithSecond);
    expect(onRefresh).not.toHaveBeenCalled();

    fireEvent.click(card);
    expect(onCardClick).not.toHaveBeenCalled();

    vi.advanceTimersByTime(PULL_CLICK_SUPPRESS_MS + 20);
    fireEvent.click(card);
    expect(onCardClick).toHaveBeenCalledTimes(1);

    // 2) 启用双指缩放（pinchRef 先于 pullRef）：单指先向下拉过阈值，第二指按下并张开，下拉立即取消回弹，双指缩放接管并正常触发列数变化
    rerender(
      createElement(Harness, {
        pinchEnabled: true,
        onRefresh,
        onCardClick,
        onPinchChange,
      }),
    );
    dispatchTouch(area, "touchstart", [touchPoint(80, 100, card, 1)]);
    dispatchTouch(area, "touchmove", [touchPoint(80, 230, card, 1)]);
    expect(getByTestId("phase").textContent).toBe("ready");

    const twoStart = [
      touchPoint(80, 230, card, 1),
      touchPoint(160, 230, card, 2),
    ];
    dispatchTouch(area, "touchstart", twoStart, [twoStart[1]]);
    expect(getByTestId("phase").textContent).toBe("idle");
    expect(getByTestId("distance").textContent).toBe("0");

    const twoSpread = [
      touchPoint(80, 230, card, 1),
      touchPoint(160 + PINCH_FIRST_STEP_PX + 6, 230, card, 2),
    ];
    dispatchTouch(area, "touchmove", twoSpread);
    expect(onPinchChange).toHaveBeenCalledWith(1);
    expect(getByTestId("cols").textContent).toBe("1");
    expect(getByTestId("phase").textContent).toBe("idle");

    dispatchTouch(area, "touchend", [], twoSpread);
    expect(onRefresh).not.toHaveBeenCalled();
  });

  it("受控 refreshing=true 防重复触发，且切出禁用（enabled=false）时立即复位", () => {
    const onRefresh = vi.fn();
    const { getByTestId, rerender } = render(
      createElement(Harness, { onRefresh, refreshing: true }),
    );
    const area = getByTestId("area");
    const card = getByTestId("work-card");

    // 外部已在刷新中时，下拉不重复触发
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 260, card)]);
    dispatchTouch(area, "touchend", [], [touchPoint(120, 260, card)]);
    expect(onRefresh).not.toHaveBeenCalled();

    // 空闲下拉触发，随后外部进入 busy，再切出 enabled=false 立即复位
    rerender(createElement(Harness, { onRefresh, refreshing: false }));
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 260, card)]);
    dispatchTouch(area, "touchend", [], [touchPoint(120, 260, card)]);
    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(getByTestId("phase").textContent).toBe("refreshing");

    rerender(createElement(Harness, { onRefresh, refreshing: true }));
    expect(getByTestId("phase").textContent).toBe("refreshing");

    rerender(
      createElement(Harness, { onRefresh, refreshing: true, enabled: false }),
    );
    expect(getByTestId("phase").textContent).toBe("idle");
    expect(getByTestId("distance").textContent).toBe("0");

    // 返回并恢复空闲后可再次拉动
    rerender(
      createElement(Harness, { onRefresh, refreshing: false, enabled: true }),
    );
    dispatchTouch(area, "touchstart", [touchPoint(120, 100, card)]);
    dispatchTouch(area, "touchmove", [touchPoint(120, 260, card)]);
    dispatchTouch(area, "touchend", [], [touchPoint(120, 260, card)]);
    expect(onRefresh).toHaveBeenCalledTimes(2);
  });
});
