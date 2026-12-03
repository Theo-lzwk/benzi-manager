import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { Rating } from "./Rating";

afterEach(cleanup);

function RatingHarness() {
  const [value, setValue] = useState<number | null>(7.5);
  return (
    <Rating value={value} fromFolder={value === 7.5} onChange={setValue} />
  );
}

test("评分左半颗、重复点击清除、键盘半分步进并显示文件夹来源", () => {
  render(<RatingHarness />);
  expect(screen.getByText("来自文件夹")).toBeTruthy();
  expect(screen.getByLabelText("当前评分").textContent).toBe("7.5 / 10");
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
  expect(screen.getByLabelText("当前评分").textContent).toBe("0.5 / 10");
  fireEvent.keyDown(heart, { key: "End" });
  expect(screen.getByLabelText("当前评分").textContent).toBe("10 / 10");
  fireEvent.keyDown(heart, { key: "Delete" });
  expect(screen.getByLabelText("当前评分").textContent).toBe("未评分");
});
