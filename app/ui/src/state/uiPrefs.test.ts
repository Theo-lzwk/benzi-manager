import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import {
  readUiPref,
  readLibraryQuery,
  writeLibraryQuery,
  usePreloadSeconds,
  useUiPref,
  writeUiPref,
} from "./uiPrefs";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  // 恢复一次成功写入，清除异常测试留下的内存值。
  writeUiPref("theme", "dark");
  localStorage.clear();
});

test("旧半分筛选与作品同步取整，新偏好只接受整数", () => {
  const key = "benzi.ui.libraryQuery";
  localStorage.setItem(
    key,
    JSON.stringify({ ratingMin: 7.5, ratingMax: 8.5, includeTags: [2] }),
  );
  const query = readLibraryQuery();
  expect(query).toMatchObject({ ratingMin: 8, ratingMax: 9, includeTags: [2] });
  writeLibraryQuery(query, []);
  expect(JSON.parse(localStorage.getItem(key)!)).toMatchObject({
    ratingVersion: 2,
    ratingMin: 8,
    ratingMax: 9,
  });
  localStorage.setItem(
    key,
    JSON.stringify({ ratingVersion: 2, ratingMin: 7.5, ratingMax: 9 }),
  );
  expect(readLibraryQuery()).toMatchObject({ ratingMin: null, ratingMax: 9 });
});

test("预加载兼容旧值，保存即时、关闭、预设与自定义，拒绝越界和小数", () => {
  const key = "benzi.ui.detail.preloadSeconds";
  for (const saved of ["-2", "301", "1.5", ""]) {
    localStorage.setItem(key, saved);
    const hook = renderHook(usePreloadSeconds);
    expect(hook.result.current[0]).toBe(3);
    hook.unmount();
  }
  localStorage.setItem(key, "0");
  const { result } = renderHook(usePreloadSeconds);
  expect(result.current[0]).toBe(0);
  for (const value of [-1, 0, 3, 5, 1, 10, 300]) {
    act(() => result.current[1](value));
    expect(result.current[0]).toBe(value);
    expect(localStorage.getItem(key)).toBe(String(value));
  }
  for (const value of [-2, 1.5, 301]) act(() => result.current[1](value));
  expect(localStorage.getItem(key)).toBe("300");
});

test("界面偏好缺失或值非法时都使用默认值", () => {
  expect(readUiPref("hideMissing")).toBe("false");
  const defaults = [
    ["sharpCorners", "false"],
    ["theme", "dark"],
    ["surfaceStyle", "acrylic"],
    ["coverFit", "crop"],
    ["gridDensity", "auto"],
  ] as const;
  for (const [name, value] of defaults) {
    expect(readUiPref(name)).toBe(value);
    localStorage.setItem("benzi.ui." + name, "invalid");
    expect(readUiPref(name)).toBe(value);
  }
});

test("四种外观材质均可持久化", () => {
  for (const surface of ["mica", "gradient", "solid", "acrylic"] as const) {
    writeUiPref("surfaceStyle", surface);
    expect(localStorage.getItem("benzi.ui.surfaceStyle")).toBe(surface);
    expect(readUiPref("surfaceStyle")).toBe(surface);
  }
});

test("写入 localStorage 后同步同一页面里挂载的 hook", () => {
  const first = renderHook(() => useUiPref("gridDensity"));
  const second = renderHook(() => useUiPref("gridDensity"));
  act(() => first.result.current[1]("8"));
  expect(second.result.current[0]).toBe("8");
  expect(localStorage.getItem("benzi.ui.gridDensity")).toBe("8");
});

test.each([
  ["reader.direction", "ltr", "rtl"],
  ["reader.fit", "window", "width"],
  ["reader.spread", "single", "double"],
  ["reader.coverAlone", "true", "false"],
  ["reader.animation", "true", "false"],
  ["diag.perfEnabled", "false", "true"],
  ["reader.pinned", "false", "true"],
] as const)("界面偏好 %s 可读写，非法值回退", (name, fallback, value) => {
  expect(readUiPref(name)).toBe(fallback);
  const key = "benzi.ui." + name;
  writeUiPref(name, value);
  expect(localStorage.getItem(key)).toBe(value);
  expect(readUiPref(name)).toBe(value);
  localStorage.setItem(key, "invalid");
  expect(readUiPref(name)).toBe(fallback);
});

test("旧阅读方向迁移后删除，新键优先，非法旧值回退", () => {
  const legacy = "benzi.viewer.direction";
  const current = "benzi.ui.reader.direction";
  localStorage.setItem(legacy, "rtl");
  expect(readUiPref("reader.direction")).toBe("rtl");
  expect(localStorage.getItem(legacy)).toBeNull();
  expect(localStorage.getItem(current)).toBe("rtl");

  writeUiPref("reader.direction", "ltr");
  localStorage.setItem(legacy, "rtl");
  expect(readUiPref("reader.direction")).toBe("ltr");
  expect(localStorage.getItem(legacy)).toBeNull();

  localStorage.removeItem(current);
  localStorage.setItem(legacy, "invalid");
  expect(readUiPref("reader.direction")).toBe("ltr");
  expect(localStorage.getItem(legacy)).toBeNull();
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
