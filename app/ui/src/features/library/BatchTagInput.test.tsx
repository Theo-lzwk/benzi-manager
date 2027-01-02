import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { BatchActions } from "./BatchActions";

afterEach(() => {
  cleanup();
  clearMocks();
});

const point = {
  button: 0,
  bubbles: true,
  cancelable: true,
  clientX: 321,
  clientY: 99,
};
function down(button: Element) {
  fireEvent(button, new MouseEvent("pointerdown", point));
}
function up(button: Element) {
  fireEvent(button, new MouseEvent("pointerup", point));
  fireEvent.mouseDown(button, point);
  fireEvent.mouseUp(button, point);
  return fireEvent.click(button, { ...point, detail: 1 });
}
const editor = () => screen.getByLabelText("Tag 名称");
const open = () =>
  fireEvent.click(screen.getByRole("button", { name: "批量加 Tag" }));
async function confirmNew() {
  await waitFor(() =>
    expect(screen.getByRole("button", { name: /确认新建/u })).toHaveProperty(
      "disabled",
      false,
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: /确认新建/u }));
}
function setup(save: (args: unknown) => Promise<void> = async () => {}) {
  const write = vi.fn(save);
  mockIPC(async (cmd, args) => {
    if (cmd === "works_add_tag") return write(args);
    if (cmd === "tags_candidates") return { items: [], next: null };
    if (cmd === "local_vocabulary") return { rows: [] };
    return [];
  });
  const view = (ids: number[]) => (
    <BatchActions workIds={ids} refresh={0} clear={vi.fn()} />
  );
  const { rerender } = render(view([1, 2]));
  open();
  fireEvent.input(editor(), { target: { value: "内容：远山" } });
  return {
    write,
    button: screen.getByLabelText("新建 Tag"),
    change: (ids: number[]) => rerender(view(ids)),
  };
}

test.each(["改名", "变更作品", "切换后还原"])(
  "批量按住期间%s，原稿不转写，独立重试使用当前选择",
  async (intent) => {
    const { write, button, change } = setup();
    if (intent === "改名") {
      down(button);
      fireEvent.input(editor(), { target: { value: "作者：新稿" } });
    } else {
      down(button);
      change([2, 3]);
      if (intent === "切换后还原") change([1, 2]);
    }
    expect(up(button)).toBe(false);
    expect(write).not.toHaveBeenCalled();
    down(button);
    expect(up(button)).toBe(true);
    await confirmNew();
    await waitFor(() => expect(button.isConnected).toBe(false));
    expect(write).toHaveBeenCalledExactlyOnceWith({
      args: {
        workIds: intent === "变更作品" ? [2, 3] : [1, 2],
        namespace: intent === "改名" ? "author" : "content",
        name: intent === "改名" ? "新稿" : "远山",
      },
    });
  },
);

test.each(["按住时提交", "忙碌时按住"])(
  "批量%s，首次返回失败时保留原稿且不自动重试",
  async (intent) => {
    let reject!: (reason: unknown) => void;
    const pending = new Promise<void>((_, fail) => {
      reject = fail;
    });
    let first = true;
    const { write, button } = setup(async () => {
      if (first) {
        first = false;
        await pending;
      }
    });
    if (intent === "按住时提交") down(button);
    fireEvent.keyDown(editor(), { key: "Enter" });
    expect(write).not.toHaveBeenCalled();
    fireEvent.click(button);
    await confirmNew();
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(button).toHaveProperty("disabled", true));
    if (intent === "忙碌时按住") down(button);
    await act(async () =>
      reject({
        code: "io",
        message: "合成断开",
        retryable: true,
        detail: null,
      }),
    );
    await waitFor(() => expect(button).toHaveProperty("disabled", false));
    expect(up(button)).toBe(false);
    expect(editor()).toHaveProperty("value", "内容：远山");
    expect(write).toHaveBeenCalledTimes(1);
    fireEvent.click(button);
    await confirmNew();
    await waitFor(() => expect(button.isConnected).toBe(false));
    expect(write).toHaveBeenCalledTimes(2);
  },
);

test("触摸期间关闭，原触点停止兼容点击，重开不沿用旧按下", async () => {
  const { button, write } = setup();
  const touch = { identifier: 5, target: button };
  down(button);
  fireEvent.touchStart(button, { changedTouches: [touch] });
  fireEvent.keyDown(editor(), { key: "Escape" });
  expect(editor()).toHaveProperty("value", "内容：远山");
  expect(button.isConnected).toBe(true);
  fireEvent.keyDown(editor(), { key: "Escape" });
  expect(button.isConnected).toBe(false);
  open();
  fireEvent.input(editor(), { target: { value: "另一次" } });
  expect(
    fireEvent.touchEnd(button, { cancelable: true, changedTouches: [touch] }),
  ).toBe(false);
  expect(write).not.toHaveBeenCalled();
  const next = screen.getByLabelText("新建 Tag");
  down(next);
  expect(up(next)).toBe(true);
  fireEvent.change(screen.getByLabelText("新建分类"), {
    target: { value: "personal" },
  });
  await confirmNew();
  await waitFor(() => expect(next.isConnected).toBe(false));
  expect(write).toHaveBeenCalledTimes(1);
});

test("批量响应迟到时不关闭已重新打开的编辑器", async () => {
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const { button, write } = setup(() => pending);
  fireEvent.keyDown(editor(), { key: "Enter" });
  expect(write).not.toHaveBeenCalled();
  fireEvent.click(button);
  await confirmNew();
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(button).toHaveProperty("disabled", true));
  fireEvent.keyDown(editor(), { key: "Escape" });
  expect(button.isConnected).toBe(false);
  open();
  await act(async () => finish());
  await waitFor(() => expect(editor()).toHaveProperty("readOnly", false));
  expect(write).toHaveBeenCalledTimes(1);
});

test("取消的触摸不吞掉后续点击，未改稿的按下跨移焦仍可提交", async () => {
  const { button, write, change } = setup();
  const touch = { identifier: 5, target: button };
  down(button);
  fireEvent.touchStart(button, { changedTouches: [touch] });
  fireEvent.pointerCancel(button);
  fireEvent.touchCancel(button, { changedTouches: [touch] });
  expect(write).not.toHaveBeenCalled();
  down(button);
  fireEvent.keyDown(button, { key: "Tab", shiftKey: true });
  change([1, 2]);
  expect(up(button)).toBe(true);
  await confirmNew();
  await waitFor(() => expect(button.isConnected).toBe(false));
  expect(write).toHaveBeenCalledExactlyOnceWith({
    args: { workIds: [1, 2], namespace: "content", name: "远山" },
  });
  expect(
    fireEvent.touchEnd(button, { cancelable: true, changedTouches: [touch] }),
  ).toBe(true);
});
