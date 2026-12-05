import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { readUiPref, useUiPref, writeUiPref } from "./uiPrefs";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  // 恢复一次成功写入，清除异常测试留下的内存值。
  writeUiPref("theme", "dark");
  localStorage.clear();
});

test("三项偏好缺失或值非法时都使用默认值", () => {
  const defaults = [
    ["theme", "dark"],
    ["coverFit", "crop"],
    ["gridDensity", "auto"],
  ] as const;
  for (const [name, value] of defaults) {
    expect(readUiPref(name)).toBe(value);
    localStorage.setItem("benzi.ui." + name, "invalid");
    expect(readUiPref(name)).toBe(value);
  }
});

test("写入 localStorage 后同步同一页面里挂载的 hook", () => {
  const first = renderHook(() => useUiPref("gridDensity"));
  const second = renderHook(() => useUiPref("gridDensity"));
  act(() => first.result.current[1]("8"));
  expect(second.result.current[0]).toBe("8");
  expect(localStorage.getItem("benzi.ui.gridDensity")).toBe("8");
});

test("localStorage 读取和写入抛异常时仍可使用和同步偏好", () => {
  const unavailable = () => {
    throw new DOMException("存储不可用", "SecurityError");
  };
  vi.stubGlobal("localStorage", { getItem: unavailable, setItem: unavailable });
  const first = renderHook(() => useUiPref("theme"));
  const second = renderHook(() => useUiPref("theme"));
  expect(first.result.current[0]).toBe("dark");
  act(() => first.result.current[1]("light"));
  expect(first.result.current[0]).toBe("light");
  expect(second.result.current[0]).toBe("light");
});
