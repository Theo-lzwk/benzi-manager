import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { useTagInputGuard } from "./useTagInputGuard";

afterEach(cleanup);

function Panel({ run }: { run: (target: string) => void }) {
  const guard = useTagInputGuard(".actions");
  return (
    <div {...guard}>
      <div className="actions">
        <button onClick={() => run("上层")}>上层</button>
      </div>
      <div>空白</div>
      <button onClick={() => run("下层")}>下层</button>
    </div>
  );
}

const at = { bubbles: true, cancelable: true, clientX: 20, clientY: 10 };
function pointer(node: Element, type: string, id: number, isPrimary = true) {
  const event = new MouseEvent(type, at);
  Object.assign(event, {
    pointerId: id,
    pointerType: id === 1 ? "mouse" : "touch",
    isPrimary,
  });
  fireEvent(node, event);
}

function activate(node: Element, id: number) {
  pointer(node, "pointerdown", id);
  if (id === 1) fireEvent.mouseDown(node, at);
  pointer(node, "pointerup", id);
  return click(node, id);
}

function click(node: Element, id: number) {
  if (id !== 1) fireEvent.mouseDown(node, at);
  fireEvent.mouseUp(node, at);
  const event = new MouseEvent("click", { ...at, detail: 1 });
  Object.assign(event, { pointerId: id });
  return fireEvent(node, event);
}

test("触控未松开时允许独立鼠标操作，另一触点取消不解除原按下的保护", () => {
  const run = vi.fn();
  const view = render(<Panel run={run} />);
  const top = view.getByText("上层");
  const lower = view.getByText("下层");
  pointer(top, "pointerdown", 2);
  pointer(lower, "pointerdown", 3, false);
  pointer(lower, "pointercancel", 3, false);
  expect(activate(lower, 1)).toBe(true);
  pointer(lower, "pointerup", 2);
  expect(click(lower, 2)).toBe(false);
  expect(run.mock.calls).toEqual([["下层"]]);
  pointer(top, "pointerdown", 4);
  pointer(top, "pointercancel", 4);
  expect(activate(top, 5)).toBe(true);
  expect(run.mock.calls).toEqual([["下层"], ["上层"]]);
});

test("按住同一按钮时辅助激活只执行一次，松开后移焦允许再次明确激活", () => {
  const run = vi.fn();
  const view = render(<Panel run={run} />);
  const top = view.getByText("上层");
  pointer(top, "pointerdown", 2);
  fireEvent.click(top);
  pointer(top, "pointerup", 2);
  expect(click(top, 2)).toBe(false);
  expect(run.mock.calls).toEqual([["上层"]]);
  fireEvent.keyDown(top, { key: "Tab" });
  expect(activate(top, 3)).toBe(true);
  expect(run).toHaveBeenCalledTimes(2);
});

test("第二击落空期间移焦再换到区域外按钮，兼容事件不激活", () => {
  const run = vi.fn();
  const view = render(<Panel run={run} />);
  const top = view.getByText("上层");
  const lower = view.getByText("下层");
  activate(top, 1);
  pointer(view.getByText("空白"), "pointerdown", 2);
  fireEvent.keyDown(top, { key: "Tab" });
  pointer(lower, "pointerup", 2);
  expect(click(lower, 2)).toBe(false);
  expect(run.mock.calls).toEqual([["上层"]]);
});

test("换库、换作品和关闭重开等重挂不复用旧的按下或连击历史", () => {
  const run = vi.fn();
  const view = render(<Panel key="first" run={run} />);
  const top = view.getByText("上层");
  activate(top, 1);
  pointer(top, "pointerdown", 2);
  view.rerender(<Panel key="second" run={run} />);
  expect(activate(view.getByText("下层"), 1)).toBe(true);
  expect(run.mock.calls).toEqual([["上层"], ["下层"]]);
});
