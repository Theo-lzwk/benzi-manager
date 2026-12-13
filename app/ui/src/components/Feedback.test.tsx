import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { NOTICE_DURATION, Toasts, type Notice } from "./Feedback";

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
});
