import { useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { FeedbackContext, createModalStack } from "../state/feedback";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Modal, NOTICE_DURATION, Toasts, type Notice } from "./Feedback";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function setup(notices: Notice[]) {
  vi.useFakeTimers();
  const dismiss = vi.fn();
  render(<Toasts notices={notices} dismiss={dismiss} />);
  return dismiss;
}

test("普通提示 3 秒后自动消失，鼠标停留时暂停计时", () => {
  const dismiss = setup([{ id: 1, message: "已移到回收站" }]);
  const toast = screen.getByRole("status").closest("article")!;
  act(() => vi.advanceTimersByTime(NOTICE_DURATION - 500));
  fireEvent.mouseEnter(toast);
  act(() => vi.advanceTimersByTime(NOTICE_DURATION * 2));
  expect(dismiss).not.toHaveBeenCalled();
  fireEvent.mouseLeave(toast);
  act(() => vi.advanceTimersByTime(NOTICE_DURATION));
  expect(dismiss).toHaveBeenCalledWith(1);
});

test("普通提示保留随时可用的关闭图标", () => {
  const dismiss = setup([{ id: 7, message: "已添加到本作" }]);
  const close = screen.getByRole("button", { name: "关闭通知" });
  expect(close.querySelector("svg")?.dataset.icon).toBe("close");
  fireEvent.click(close);
  expect(dismiss).toHaveBeenCalledWith(7);
});

test("错误提示不会自动消失", () => {
  const dismiss = setup([
    {
      id: 2,
      message: "无法移到回收站",
      error: { code: "io", message: "无法移到回收站", retryable: false },
    } as Notice,
  ]);
  act(() => vi.advanceTimersByTime(NOTICE_DURATION * 5));
  expect(dismiss).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "关闭通知" }));
  expect(dismiss).toHaveBeenCalledWith(2);
});

// 模拟 AppFrame 的通知状态与实际 Modal 登记顺序，回执同批关闭最上层。
function FeedbackHost({ nested }: { nested: boolean }) {
  const [host, setHost] = useState<HTMLElement>();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [depth, setDepth] = useState(1);
  const feedback = useMemo(
    () => ({
      report: vi.fn(),
      notify: vi.fn(),
      ...createModalStack(setHost),
    }),
    [],
  );
  const toasts = <Toasts notices={notices} dismiss={() => setNotices([])} />;
  const close = () => setDepth(0);
  return (
    <FeedbackContext.Provider value={feedback}>
      {nested && depth > 0 && (
        <Modal title="下层" onClose={close}>
          <input aria-label="草稿" defaultValue="保留输入" />
          <button onClick={() => setDepth(2)}>打开确认</button>
          <button onClick={close}>关闭下层</button>
        </Modal>
      )}
      {depth === (nested ? 2 : 1) && (
        <Modal title="确认" onClose={close}>
          <button
            onClick={() => {
              setNotices([{ id: 1, message: "首次回执" }]);
              setDepth(depth - 1);
            }}
          >
            完成
          </button>
        </Modal>
      )}
      {host ? createPortal(toasts, host) : toasts}
    </FeedbackContext.Provider>
  );
}

test.each([false, true])(
  "首条回执随弹窗关闭时跳过已断开的宿主，通知交接不丢失，嵌套=%s",
  (nested) => {
    const descriptor = Object.getOwnPropertyDescriptor(
      HTMLElement.prototype,
      "showPopover",
    );
    const show = vi.fn(function (this: HTMLElement) {
      if (!this.isConnected) throw new Error("通知宿主已经断开");
    });
    Object.defineProperty(HTMLElement.prototype, "showPopover", {
      configurable: true,
      value: show,
    });
    try {
      render(<FeedbackHost nested={nested} />);
      if (nested) fireEvent.click(screen.getByText("打开确认"));
      fireEvent.click(screen.getByText("完成"));
      expect(screen.queryByRole("dialog", { name: "确认" })).toBeNull();
      const toast = screen.getByText("首次回执");
      expect(show).toHaveBeenCalledTimes(nested ? 1 : 0);
      if (nested) {
        expect(toast.closest("dialog")).toBe(
          screen.getByRole("dialog", { name: "下层" }),
        );
        expect(screen.getByLabelText("草稿")).toHaveProperty(
          "value",
          "保留输入",
        );
        fireEvent.click(screen.getByText("关闭下层"));
      }
      expect(screen.getByText("首次回执").closest("dialog")).toBeNull();
      fireEvent.click(screen.getByLabelText("关闭通知"));
      expect(screen.queryByText("首次回执")).toBeNull();
    } finally {
      if (descriptor)
        Object.defineProperty(HTMLElement.prototype, "showPopover", descriptor);
      else Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
    }
  },
);
