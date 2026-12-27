import { createElement, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  createEvent,
  fireEvent,
  render,
  renderHook,
} from "@testing-library/react";
import {
  PINCH_CLICK_SUPPRESS_MS,
  PINCH_FIRST_STEP_PX,
  PINCH_NEXT_STEP_PX,
  usePinchScale,
  type PinchDirection,
} from "./usePinchScale";
import {
  LIST_SIZE_DEFAULT,
  LIST_SIZE_MAX,
  LIST_SIZE_MIN,
  useColumns,
  useListSize,
} from "./useColumns";

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function pair(
  dist: number,
  target?: Element,
  { x0 = 60, y0 = 200 }: { x0?: number; y0?: number } = {},
) {
  return [
    { identifier: 1, clientX: x0, clientY: y0, target },
    { identifier: 2, clientX: x0 + dist, clientY: y0, target },
  ];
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

function PinchHarness({
  initial = 2,
  min = 2,
  max = 5,
  direction = "decreaseOnSpread" as PinchDirection,
  enabled = true,
  onChange,
  onCardClick,
  showMenu = false,
  showDialog = false,
  openNativeDialog = false,
}: {
  initial?: number;
  min?: number;
  max?: number;
  direction?: PinchDirection;
  enabled?: boolean;
  onChange?: (next: number) => void;
  onCardClick?: () => void;
  showMenu?: boolean;
  showDialog?: boolean;
  openNativeDialog?: boolean;
}) {
  const [value, setValue] = useState(initial);
  const pinchRef = usePinchScale({
    enabled,
    value,
    min,
    max,
    direction,
    onChange(next) {
      setValue(next);
      onChange?.(next);
    },
  });

  return createElement(
    "div",
    null,
    createElement("div", { "data-testid": "value" }, String(value)),
    showMenu && createElement("div", { role: "menu" }, "菜单"),
    showDialog && createElement("div", { role: "dialog" }, "弹层"),
    openNativeDialog && createElement("dialog", { open: true }, "原生弹层"),
    createElement(
      "div",
      { ref: pinchRef, "data-testid": "area" },
      createElement(
        "div",
        { className: "searchField" },
        createElement("input", { "data-testid": "search-input" }),
      ),
      createElement(
        "div",
        { className: "favToolbar" },
        createElement(
          "button",
          { type: "button", "data-testid": "toolbar-btn" },
          "列数",
        ),
      ),
      createElement(
        "button",
        {
          type: "button",
          className: "card",
          "data-testid": "card",
          onClick: onCardClick,
        },
        "合成作品",
      ),
      createElement("div", { "data-testid": "blank" }, "空白区域"),
    ),
  );
}

describe("usePinchScale", () => {
  it("支持首档 18px 灵敏触发、张开放大/捏合缩小、缓慢捏合、一手势连续多档与最小/最大边界夹紧", () => {
    vi.stubGlobal("innerWidth", 390);
    const changes: number[] = [];
    const { getByTestId } = render(
      createElement(PinchHarness, {
        initial: 3,
        min: 2,
        max: 5,
        direction: "decreaseOnSpread",
        onChange: (n) => changes.push(n),
      }),
    );
    const area = getByTestId("area");

    // 低于首档阈值（14px < 18px）不触发
    dispatchTouch(area, "touchstart", pair(120, area));
    const smallMove = dispatchTouch(area, "touchmove", pair(106, area));
    expect(smallMove.defaultPrevented).toBe(true);
    dispatchTouch(area, "touchend", []);
    expect(getByTestId("value").textContent).toBe("3");
    expect(changes).toEqual([]);

    // 缓慢捏合（每次仅移动 3px）累积达到首档 18px 后触发 +1 列（3 -> 4），继续同向跨过次档 24px 触发第二档（4 -> 5），再捏合夹紧在 max=5
    dispatchTouch(area, "touchstart", pair(200, area));
    for (let d = 197; d >= 182; d -= 3) {
      dispatchTouch(area, "touchmove", pair(d, area));
    }
    expect(getByTestId("value").textContent).toBe("4");

    // 继续同向次档（需要再移动 PINCH_NEXT_STEP_PX = 24px）
    dispatchTouch(area, "touchmove", pair(162, area)); // -20px < 24px 尚未触发次档
    expect(getByTestId("value").textContent).toBe("4");
    dispatchTouch(area, "touchmove", pair(158, area)); // -24px -> 触发第二档（4 -> 5）
    expect(getByTestId("value").textContent).toBe("5");

    // 到达上限继续捏合保持夹紧在 5，不额外回调
    dispatchTouch(area, "touchmove", pair(120, area));
    expect(getByTestId("value").textContent).toBe("5");
    expect(changes).toEqual([4, 5]);

    // 在上限处直接反向张开（+24px 迟滞）立即生效（5 -> 4 -> 3 -> 2），下限夹紧在 2
    dispatchTouch(area, "touchmove", pair(134, area)); // +14px 反向抖动被迟滞过滤
    expect(getByTestId("value").textContent).toBe("5");
    dispatchTouch(area, "touchmove", pair(144, area)); // +24px -> 5 -> 4
    dispatchTouch(area, "touchmove", pair(168, area)); // +24px -> 4 -> 3
    dispatchTouch(area, "touchmove", pair(192, area)); // +24px -> 3 -> 2
    dispatchTouch(area, "touchmove", pair(240, area)); // 下限夹紧在 2
    dispatchTouch(area, "touchend", []);
    expect(getByTestId("value").textContent).toBe("2");
    expect(changes).toEqual([4, 5, 4, 3, 2]);
    expect(PINCH_FIRST_STEP_PX).toBeGreaterThanOrEqual(16);
    expect(PINCH_FIRST_STEP_PX).toBeLessThanOrEqual(20);
    expect(PINCH_NEXT_STEP_PX).toBeGreaterThanOrEqual(PINCH_FIRST_STEP_PX);
  });

  it("双指 touchmove 调用 preventDefault() 阻止浏览器原生缩放，单指纵向滑动不调用 preventDefault()", () => {
    vi.stubGlobal("innerWidth", 390);
    const { getByTestId } = render(
      createElement(PinchHarness, { initial: 1, min: 0, max: 3 }),
    );
    const blank = getByTestId("blank");

    // 单指纵向滑动不阻断滚动
    dispatchTouch(blank, "touchstart", [
      { identifier: 1, clientX: 140, clientY: 200, target: blank },
    ]);
    const singleMove = dispatchTouch(blank, "touchmove", [
      { identifier: 1, clientX: 140, clientY: 120, target: blank },
    ]);
    expect(singleMove.defaultPrevented).toBe(false);
    dispatchTouch(blank, "touchend", []);

    // 双指移动调用 preventDefault()
    dispatchTouch(blank, "touchstart", pair(100, blank));
    const twoFingerMove = dispatchTouch(blank, "touchmove", pair(122, blank));
    expect(twoFingerMove.defaultPrevented).toBe(true);
    dispatchTouch(blank, "touchend", []);
  });

  it("排除搜索框、工具栏、菜单/弹层与系统左右边缘双指，并在 touchcancel 后彻底复位", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId, rerender } = render(
      createElement(PinchHarness, {
        initial: 1,
        min: 0,
        max: 3,
        direction: "increaseOnSpread",
        onChange,
      }),
    );

    // 搜索框与工具栏不接管双指缩放
    for (const id of ["search-input", "toolbar-btn"]) {
      const el = getByTestId(id);
      dispatchTouch(el, "touchstart", pair(100, el));
      const move = dispatchTouch(el, "touchmove", pair(160, el));
      expect(move.defaultPrevented).toBe(false);
      dispatchTouch(el, "touchend", []);
    }
    expect(onChange).not.toHaveBeenCalled();

    // 两指都在系统左边缘返回热区（<=24px）时不接管
    const area = getByTestId("area");
    dispatchTouch(area, "touchstart", [
      { identifier: 1, clientX: 8, clientY: 160, target: area },
      { identifier: 2, clientX: 16, clientY: 220, target: area },
    ]);
    const edgeMove = dispatchTouch(area, "touchmove", [
      { identifier: 1, clientX: 8, clientY: 120, target: area },
      { identifier: 2, clientX: 16, clientY: 260, target: area },
    ]);
    expect(edgeMove.defaultPrevented).toBe(false);
    dispatchTouch(area, "touchend", []);
    expect(onChange).not.toHaveBeenCalled();

    // 存在可见菜单/弹层时不接管
    for (const props of [
      { showMenu: true },
      { showDialog: true },
      { openNativeDialog: true },
    ]) {
      rerender(
        createElement(PinchHarness, {
          initial: 1,
          min: 0,
          max: 3,
          direction: "increaseOnSpread",
          onChange,
          ...props,
        }),
      );
      dispatchTouch(area, "touchstart", pair(100, area));
      const move = dispatchTouch(area, "touchmove", pair(160, area));
      expect(move.defaultPrevented).toBe(false);
      dispatchTouch(area, "touchend", []);
    }
    expect(onChange).not.toHaveBeenCalled();

    // 关闭弹层后，touchcancel 干净复位，下一次双指仍可正常触发
    rerender(
      createElement(PinchHarness, {
        initial: 1,
        min: 0,
        max: 3,
        direction: "increaseOnSpread",
        onChange,
      }),
    );
    dispatchTouch(area, "touchstart", pair(100, area));
    dispatchTouch(area, "touchmove", pair(110, area));
    dispatchTouch(area, "touchcancel", []);

    dispatchTouch(area, "touchstart", pair(100, area));
    dispatchTouch(area, "touchmove", pair(122, area));
    dispatchTouch(area, "touchend", []);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith(2);
  });

  it("双指缩放结束后短时抑制残余合成 click，超时或下一次真实按下后恢复卡片点击", () => {
    vi.stubGlobal("innerWidth", 390);
    let now = 10_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    const onCardClick = vi.fn();
    const { getByTestId } = render(
      createElement(PinchHarness, {
        initial: 1,
        min: 0,
        max: 3,
        direction: "increaseOnSpread",
        onCardClick,
      }),
    );
    const card = getByTestId("card");

    // 卡片上双指缩放 -> 紧随其后的合成 click 被抑制
    dispatchTouch(card, "touchstart", pair(100, card));
    dispatchTouch(card, "touchmove", pair(130, card));
    dispatchTouch(card, "touchend", []);
    fireEvent.click(card);
    expect(onCardClick).not.toHaveBeenCalled();

    // 超过抑制窗口后允许点击
    now += PINCH_CLICK_SUPPRESS_MS + 10;
    fireEvent.click(card);
    expect(onCardClick).toHaveBeenCalledTimes(1);

    // 再次缩放后，即使仍在抑制窗口内，用户发起新的真实 pointerdown + click 会立即恢复
    dispatchTouch(card, "touchstart", pair(130, card));
    dispatchTouch(card, "touchmove", pair(100, card));
    dispatchTouch(card, "touchend", []);
    fireEvent.pointerDown(card);
    fireEvent.click(card);
    expect(onCardClick).toHaveBeenCalledTimes(2);
  });
});

describe("useListSize 与 useColumns 独立持久化及内外屏分离", () => {
  it("列表尺寸档位与图墙列数独立持久化，且内外屏分开存储并夹紧在合法范围", () => {
    vi.stubGlobal("innerWidth", 390);
    vi.stubGlobal("innerHeight", 844);

    const { result, rerender } = renderHook(
      (view: "shelf" | "collectionBooks" | "author") => ({
        grid: useColumns(view),
        list: useListSize(view),
      }),
      { initialProps: "shelf" as "shelf" | "collectionBooks" | "author" },
    );

    // 外屏默认值
    expect(result.current.list.listSize).toBe(LIST_SIZE_DEFAULT);
    expect(result.current.grid.columns).toBe(2);

    // 调整外屏书架列表尺寸为最大档（3），图墙列数保持不变
    act(() => result.current.list.setListSize(LIST_SIZE_MAX));
    expect(result.current.list.listSize).toBe(LIST_SIZE_MAX);
    expect(localStorage.getItem("mobile.listSize.view.shelf.outer")).toBe(
      String(LIST_SIZE_MAX),
    );
    expect(result.current.grid.columns).toBe(2);

    // 调整图墙列数为 4，列表尺寸保持不变
    act(() => result.current.grid.setColumns(4));
    expect(result.current.grid.columns).toBe(4);
    expect(result.current.list.listSize).toBe(LIST_SIZE_MAX);

    // 切换到作者页与合集作品页，各有独立列表档位
    rerender("author");
    expect(result.current.list.listSize).toBe(LIST_SIZE_DEFAULT);
    act(() => result.current.list.setListSize(LIST_SIZE_MIN));
    expect(localStorage.getItem("mobile.listSize.view.author.outer")).toBe(
      String(LIST_SIZE_MIN),
    );

    rerender("shelf");
    expect(result.current.list.listSize).toBe(LIST_SIZE_MAX);

    // 展开至折叠内屏（inner）：读取独立内屏存储，互不覆盖
    vi.stubGlobal("innerWidth", 840);
    vi.stubGlobal("innerHeight", 970);
    act(() => {
      fireEvent.resize(window);
    });
    expect(result.current.list.listSize).toBe(LIST_SIZE_DEFAULT);
    act(() => result.current.list.setListSize(2));
    expect(localStorage.getItem("mobile.listSize.view.shelf.inner")).toBe("2");
    expect(localStorage.getItem("mobile.listSize.view.shelf.outer")).toBe(
      String(LIST_SIZE_MAX),
    );

    // 回到外屏恢复外屏档位
    vi.stubGlobal("innerWidth", 390);
    vi.stubGlobal("innerHeight", 844);
    act(() => {
      fireEvent.resize(window);
    });
    expect(result.current.list.listSize).toBe(LIST_SIZE_MAX);
  });
});
