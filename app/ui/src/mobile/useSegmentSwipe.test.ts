import { createElement, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { useSegmentSwipe } from "./useSegmentSwipe";
import { capture, restore } from "./scrollAnchor";
import type { Page } from "./navigation";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function makeTouches(
  target: Element,
  x: number,
  y: number,
  count = 1,
  identifier = 1,
) {
  return Array.from({ length: count }, (_, idx) => ({
    identifier: identifier + idx,
    clientX: x + idx * 24,
    clientY: y,
    pageX: x + idx * 24,
    pageY: y,
    target,
  }));
}

function Harness({
  initial = 0,
  enabled = true,
  onChange,
  onCardClick,
  showMenu = false,
  showDialog = false,
  hiddenDialog = false,
}: {
  initial?: number;
  enabled?: boolean;
  onChange?: (next: number) => void;
  onCardClick?: () => void;
  showMenu?: boolean;
  showDialog?: boolean;
  hiddenDialog?: boolean;
}) {
  const [segment, setSegment] = useState(initial);
  const swipe = useSegmentSwipe({
    enabled,
    segment,
    onChange(next) {
      setSegment(next);
      onChange?.(next);
    },
  });

  return createElement(
    "div",
    null,
    createElement("div", { "data-testid": "segment" }, String(segment)),
    showMenu && createElement("div", { role: "menu" }, "菜单"),
    showDialog && createElement("div", { role: "dialog" }, "弹窗"),
    hiddenDialog &&
      createElement(
        "div",
        { hidden: true },
        createElement("div", { role: "dialog" }, "隐藏弹窗"),
      ),
    createElement(
      "div",
      { className: "favoritesSwipeArea", "data-testid": "area", ...swipe },
      createElement(
        "button",
        {
          type: "button",
          className: "card",
          "data-testid": "card",
          onClick: onCardClick,
        },
        createElement("span", { "data-testid": "card-title" }, "测试卡片"),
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
        "div",
        { className: "searchField" },
        createElement("input", {
          "data-testid": "search-input",
          defaultValue: "",
        }),
      ),
      createElement(
        "button",
        { type: "button", "data-testid": "pager-btn" },
        "下一页",
      ),
      createElement(
        "div",
        {
          "data-testid": "hscroll",
          style: { overflowX: "auto" },
        },
        createElement("div", { "data-testid": "hscroll-child" }, "横向列表"),
      ),
    ),
  );
}

describe("useSegmentSwipe", () => {
  it("合集(0)→系列(1)→单页书签(2)顺序横滑、首尾不循环、快速反向连滑", () => {
    vi.stubGlobal("innerWidth", 390);
    const changes: number[] = [];
    const { getByTestId } = render(
      createElement(Harness, { onChange: (n) => changes.push(n) }),
    );
    const area = getByTestId("area");

    // 0 右滑：首段不循环
    fireEvent.touchStart(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 220, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 220, 200),
    });
    expect(changes).toEqual([]);

    // 0 -> 1 -> 2
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 150, 204) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 150, 204),
    });
    expect(getByTestId("segment").textContent).toBe("1");

    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 150, 204) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 150, 204),
    });
    expect(getByTestId("segment").textContent).toBe("2");

    // 2 左滑：末段不循环
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 140, 202) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 140, 202),
    });
    expect(getByTestId("segment").textContent).toBe("2");

    // 快速反向连滑：2 -> 1 -> 2 -> 1 -> 0
    for (const [fromX, toX] of [
      [120, 240],
      [250, 130],
      [120, 240],
      [120, 240],
    ]) {
      fireEvent.touchStart(area, { touches: makeTouches(area, fromX, 200) });
      fireEvent.touchMove(area, { touches: makeTouches(area, toX, 202) });
      fireEvent.touchEnd(area, {
        touches: [],
        changedTouches: makeTouches(area, toX, 202),
      });
    }
    expect(changes).toEqual([1, 2, 1, 2, 1, 0]);
  });

  it("严格校验距离(>48px)与横纵比(>1.5倍)阈值", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId } = render(createElement(Harness, { onChange }));
    const area = getByTestId("area");

    // dx = -48（未超过 48）不触发
    fireEvent.touchStart(area, { touches: makeTouches(area, 200, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 152, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 152, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // dx = -60, dy = 40（60 <= 40 * 1.5）不触发
    fireEvent.touchStart(area, { touches: makeTouches(area, 220, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 200, 205) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 160, 240) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 160, 240),
    });
    expect(onChange).not.toHaveBeenCalled();

    // dx = -49, dy = 0 触发一次
    fireEvent.touchStart(area, { touches: makeTouches(area, 200, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 151, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 151, 200),
    });
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith(1);
  });

  it("忽略系统左右边缘返回热区(<=24px / >=innerWidth-24px)", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId } = render(
      createElement(Harness, { initial: 1, onChange }),
    );
    const area = getByTestId("area");

    // 左边缘 <= 24px 忽略
    fireEvent.touchStart(area, { touches: makeTouches(area, 24, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 160, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 160, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 右边缘 >= 390 - 24 = 366px 忽略
    fireEvent.touchStart(area, { touches: makeTouches(area, 366, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 200, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 200, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 25px 起点允许右滑
    fireEvent.touchStart(area, { touches: makeTouches(area, 25, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 140, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 140, 200),
    });
    expect(onChange).toHaveBeenCalledWith(0);
  });

  it("纵向滚动优先锁轴，多指缩放与 touchcancel 立即取消手势", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId } = render(createElement(Harness, { onChange }));
    const area = getByTestId("area");

    // 先纵滑 14px 锁死纵向，即使后续横移 120px 也不触发
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 246, 214) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 214) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 214),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 双指起手忽略
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200, 2) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200, 2) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200, 1),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 单指起手后中途加入第二指（捏合缩放）立即取消
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200, 1) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 210, 200, 2) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200, 1) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200, 1),
    });
    expect(onChange).not.toHaveBeenCalled();

    // touchcancel 取消
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 130, 200) });
    fireEvent.touchCancel(area, {
      touches: [],
      changedTouches: makeTouches(area, 130, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 单指横向移动后中途第二指按下（touchStart 2 指），横滑立即让出竞争
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200, 1) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 220, 200, 1) });
    fireEvent.touchStart(area, { touches: makeTouches(area, 220, 200, 2) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 130, 200, 1) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 130, 200, 1),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 内层手势（如双指缩放）对 touchmove 调用 preventDefault 后立即让出，复位后下一次单指横滑仍正常
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200, 1) });
    const preventedMove = new Event("touchmove", {
      bubbles: true,
      cancelable: true,
    });
    Object.defineProperty(preventedMove, "touches", {
      value: makeTouches(area, 130, 200, 1),
    });
    preventedMove.preventDefault();
    fireEvent(area, preventedMove);
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 130, 200, 1),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 彻底复位后下一次干净单指左滑正常切段
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200, 1) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 130, 200, 1) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 130, 200, 1),
    });
    expect(onChange).toHaveBeenCalledWith(1);
  });

  it("尊重长按(>450ms静止取消)，但早期起滑的慢速横滑仍可触发", () => {
    vi.useFakeTimers();
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId } = render(createElement(Harness, { onChange }));
    const area = getByTestId("area");

    // 按下静止 500ms 后再横移 -> 视为长按不触发
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200) });
    act(() => {
      vi.advanceTimersByTime(500);
    });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 100ms 内已产生横向位移锁轴，随后慢速拖完 -> 正常触发
    fireEvent.touchStart(area, { touches: makeTouches(area, 250, 200) });
    act(() => {
      vi.advanceTimersByTime(100);
    });
    fireEvent.touchMove(area, { touches: makeTouches(area, 230, 200) });
    act(() => {
      vi.advanceTimersByTime(500);
    });
    fireEvent.touchMove(area, { touches: makeTouches(area, 140, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 140, 200),
    });
    expect(onChange).toHaveBeenCalledWith(1);
  });

  it("允许在 .card 上起滑并屏蔽合成 click，下一次真实按下后可正常点击卡片", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const onCardClick = vi.fn();
    const { getByTestId } = render(
      createElement(Harness, { onChange, onCardClick }),
    );
    const cardTitle = getByTestId("card-title");
    const card = getByTestId("card");

    // 在卡片子节点上左滑 -> 切段且屏蔽随后的合成 click
    fireEvent.touchStart(cardTitle, {
      touches: makeTouches(cardTitle, 250, 200),
    });
    fireEvent.touchMove(cardTitle, {
      touches: makeTouches(cardTitle, 130, 202),
    });
    fireEvent.touchEnd(cardTitle, {
      touches: [],
      changedTouches: makeTouches(cardTitle, 130, 202),
    });
    expect(onChange).toHaveBeenCalledWith(1);

    fireEvent.click(card);
    expect(onCardClick).not.toHaveBeenCalled();

    // 下一次真实点击（带 pointerdown）立刻恢复可点击
    fireEvent.pointerDown(card);
    fireEvent.click(card);
    expect(onCardClick).toHaveBeenCalledTimes(1);
  });

  it("排除工具栏、搜索框、非卡片按钮、横向滚动容器及打开的菜单/弹层，enabled=false 时禁用", () => {
    vi.stubGlobal("innerWidth", 390);
    const onChange = vi.fn();
    const { getByTestId, rerender } = render(
      createElement(Harness, { onChange }),
    );

    // 排除控件起点
    for (const id of ["toolbar-btn", "search-input", "pager-btn"]) {
      const el = getByTestId(id);
      fireEvent.touchStart(el, { touches: makeTouches(el, 260, 200) });
      fireEvent.touchMove(el, { touches: makeTouches(el, 120, 200) });
      fireEvent.touchEnd(el, {
        touches: [],
        changedTouches: makeTouches(el, 120, 200),
      });
    }
    expect(onChange).not.toHaveBeenCalled();

    // 排除真正存在横向溢出的祖先容器
    const hscroll = getByTestId("hscroll");
    const hchild = getByTestId("hscroll-child");
    Object.defineProperty(hscroll, "scrollWidth", { value: 600 });
    Object.defineProperty(hscroll, "clientWidth", { value: 300 });
    fireEvent.touchStart(hchild, { touches: makeTouches(hchild, 260, 200) });
    fireEvent.touchMove(hchild, { touches: makeTouches(hchild, 120, 200) });
    fireEvent.touchEnd(hchild, {
      touches: [],
      changedTouches: makeTouches(hchild, 120, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // 打开菜单或弹窗时禁止横滑
    rerender(createElement(Harness, { onChange, showMenu: true }));
    const area = getByTestId("area");
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    rerender(createElement(Harness, { onChange, showDialog: true }));
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // enabled=false（如系列详情内）不触发
    rerender(createElement(Harness, { onChange, enabled: false }));
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200),
    });
    expect(onChange).not.toHaveBeenCalled();

    // hidden 容器内的旧弹窗不阻断横滑
    rerender(createElement(Harness, { onChange, hiddenDialog: true }));
    fireEvent.touchStart(area, { touches: makeTouches(area, 260, 200) });
    fireEvent.touchMove(area, { touches: makeTouches(area, 120, 200) });
    fireEvent.touchEnd(area, {
      touches: [],
      changedTouches: makeTouches(area, 120, 200),
    });
    expect(onChange).toHaveBeenCalledWith(1);
  });

  it("scrollAnchor 兼容 data-scroll-anchor 与 data-work-id 并在重排后精准恢复", () => {
    const root = document.createElement("main");
    const colCard = document.createElement("button");
    colCard.dataset.scrollAnchor = "105";
    root.append(colCard);
    root.getBoundingClientRect = () => new DOMRect(0, 40, 390, 700);
    colCard.getBoundingClientRect = () => new DOMRect(0, 10, 120, 160);
    const page: Page = { tab: 1, segment: 1 };
    capture(root, page);
    expect(page.anchor).toEqual({ id: 105, index: 0, offset: -30 });

    // 模拟折叠展开后卡片位置重排
    colCard.getBoundingClientRect = () => new DOMRect(0, 250, 120, 160);
    expect(restore(root, page)).toBe(true);
    expect(root.scrollTop).toBe(240);
  });
});
