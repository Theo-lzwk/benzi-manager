import { QuickRating } from "./WorkTile";
import { Modal } from "./Feedback";
import { createLibraryMock } from "../mocks/libraryMock";
import type { WorkDetail } from "../ipc";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { Rating } from "./Rating";

afterEach(cleanup);

function RatingHarness() {
  const [value, setValue] = useState<number | null>(7);
  return <Rating value={value} fromFolder={value === 7} onChange={setValue} />;
}

test("评分左半颗、重复点击清除、键盘整数步进并显示文件夹来源", () => {
  render(<RatingHarness />);
  expect(screen.getByText("来自文件夹")).toBeTruthy();
  expect(screen.getByLabelText("当前评分").textContent).toBe("7 / 10");
  const heart = screen.getByRole("button", { name: "3 颗心" });
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(20, 0, 30, 32),
  );
  fireEvent.click(heart, { clientX: 24, detail: 1 });
  expect(screen.getByLabelText("当前评分").textContent).toBe("5 / 10");
  expect(screen.queryByText("来自文件夹")).toBeNull();
  fireEvent.click(heart, { clientX: 24, detail: 1 });
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");
  fireEvent.keyDown(heart, { key: "ArrowRight" });
  expect(screen.getByLabelText("当前评分").textContent).toBe("1 / 10");
  fireEvent.keyDown(heart, { key: "End" });
  expect(screen.getByLabelText("当前评分").textContent).toBe("10 / 10");
  fireEvent.keyDown(heart, { key: "Delete" });
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");
});

test("半颗与整颗跟随鼠标，离开恢复，点击写入预览分数", () => {
  const change = vi.fn();
  render(<Rating value={7} onChange={change} />);
  const heart = screen.getByRole("button", { name: "3 颗心" });
  const score = screen.getByLabelText("当前评分");
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(20, 0, 30, 32),
  );
  fireEvent.mouseMove(heart, { clientX: 24 });
  expect(score.textContent).toBe("5 / 10");
  expect(heart.querySelector("svg")?.dataset.hovered).toBe("true");
  fireEvent.mouseMove(heart, { clientX: 40 });
  expect(score.textContent).toBe("6 / 10");
  expect(heart.querySelector("svg path[opacity]")).toBeNull();
  expect(heart.querySelectorAll("svg path")).toHaveLength(1);
  fireEvent.mouseLeave(heart);
  expect(score.textContent).toBe("7 / 10");
  expect(heart.querySelector("svg")?.dataset.hovered).toBeUndefined();
  fireEvent.mouseMove(heart, { clientX: 24 });
  expect(score.textContent).toBe("5 / 10");
  fireEvent.click(heart, { clientX: 24, detail: 1 });
  expect(change).toHaveBeenCalledExactlyOnceWith(5);
  expect(heart.querySelector("svg")?.dataset.bounce).toBe("true");
});

test("禁用的爱心不预览或写入", () => {
  const change = vi.fn();
  render(<Rating value={7} disabled onChange={change} />);
  const heart = screen.getByRole("button", { name: "3 颗心" });
  fireEvent.mouseMove(heart, { clientX: 24 });
  expect(screen.getByLabelText("当前评分").textContent).toBe("7 / 10");
  expect(heart.querySelector("svg")?.dataset.hovered).toBeUndefined();
  fireEvent.click(heart, { clientX: 24, detail: 1 });
  expect(change).not.toHaveBeenCalled();
});

test("覆盖未评/1/2/9/10/清除契约，第 9 半格渲染四颗半满心且不乘除 2", () => {
  const submitted: Array<number | null> = [];
  function Controlled() {
    const [value, setValue] = useState<number | null>(null);
    return (
      <Rating
        value={value}
        onChange={(next) => {
          submitted.push(next);
          setValue(next);
        }}
      />
    );
  }
  render(<Controlled />);
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");
  expect(screen.queryByRole("button", { name: "重置评分" })).toBeNull();

  const hearts = [1, 2, 3, 4, 5].map((n) =>
    screen.getByRole("button", { name: `${n} 颗心` }),
  );
  hearts.forEach((btn, index) => {
    vi.spyOn(btn, "getBoundingClientRect").mockReturnValue(
      new DOMRect(index * 30, 0, 30, 32),
    );
  });

  // 未评时 5 颗空心轮廓均可见且使用 currentColor
  expect(
    hearts.every(
      (btn) =>
        btn.querySelector("svg path")?.getAttribute("fill") === "currentColor",
    ),
  ).toBe(true);

  fireEvent.click(hearts[0], { clientX: 5, detail: 1 }); // 1
  fireEvent.click(hearts[0], { clientX: 25, detail: 1 }); // 2
  fireEvent.click(hearts[4], { clientX: 125, detail: 1 }); // 9（四颗半）
  expect(screen.getByLabelText("当前评分").textContent).toBe("9 / 10");
  expect(
    hearts.map((btn) =>
      Number(btn.querySelector("clipPath rect")?.getAttribute("width") ?? 0),
    ),
  ).toEqual([24, 24, 24, 24, 12]);

  fireEvent.click(hearts[4], { clientX: 145, detail: 1 }); // 10
  expect(
    hearts.map((btn) =>
      Number(btn.querySelector("clipPath rect")?.getAttribute("width") ?? 0),
    ),
  ).toEqual([24, 24, 24, 24, 24]);

  const clearRating = screen.getByRole("button", { name: "重置评分" });
  expect(clearRating.querySelector("svg")?.dataset.icon).toBe("eraser");
  fireEvent.click(clearRating); // null
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");
  expect(submitted).toEqual([1, 2, 9, 10, null]);
});

test("笔记弹窗遮住快捷评分时，Esc 和取消按钮只交给弹窗", async () => {
  const mock = createLibraryMock(1);
  const { card } = (await mock("work_get", {
    args: { workId: 1 },
  })) as WorkDetail;
  const close = vi.fn();
  const cancel = vi.fn();
  const trigger = document.createElement("button");
  const quick = (
    <QuickRating
      quick={{ card, trigger }}
      close={close}
      saved={vi.fn()}
      pending={{ current: new Set() }}
    />
  );
  const view = render(
    <>
      {quick}
      <Modal title="保存作品笔记？" onClose={cancel}>
        <button onClick={cancel}>取消</button>
      </Modal>
    </>,
  );
  const button = screen.getByRole("button", { name: "取消" });
  fireEvent.keyDown(button, { key: "Escape" });
  expect(close).not.toHaveBeenCalled();
  fireEvent.pointerDown(button, { button: 0 });
  fireEvent.click(button);
  expect(cancel).toHaveBeenCalledOnce();
  expect(close).not.toHaveBeenCalled();
  view.rerender(<>{quick}</>);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(close).toHaveBeenCalledOnce();
});
