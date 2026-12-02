import { afterEach, expect, test, vi } from "vitest";
import { coverUrl, pageUrl } from "./protocol";

afterEach(() => {
  vi.restoreAllMocks();
});

test.each([
  ["Mozilla/5.0 (Windows NT 10.0; Win64; x64)", "http://benzi.localhost"],
  ["Mozilla/5.0 (X11; Linux x86_64)", "benzi://localhost"],
  ["Mozilla/5.0 (Macintosh; Intel Mac OS X)", "benzi://localhost"],
])("根据平台构造封面和页面 URL", (userAgent, origin) => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
  expect(coverUrl(0, "a")).toBe(`${origin}/cover/0?v=a`);
  const rev = "0123456789abcdef".repeat(2);
  expect(pageUrl(12, 0, rev)).toBe(`${origin}/page/12/0?v=${rev}`);
});

test.each([-1, 0.5, NaN, Infinity, 2 ** 53])("拒绝非法数字 %s", (value) => {
  expect(() => coverUrl(value, "a")).toThrow(RangeError);
  expect(() => pageUrl(value, 0, "a")).toThrow(RangeError);
  expect(() => pageUrl(1, value, "a")).toThrow(RangeError);
});

test.each(["", "a".repeat(33), "AB", "g", "a\n", "a&x=1", "%61"])(
  "拒绝非法修订号 %j",
  (rev) => {
    expect(() => coverUrl(1, rev)).toThrow(TypeError);
    expect(() => pageUrl(1, 0, rev)).toThrow(TypeError);
  },
);
