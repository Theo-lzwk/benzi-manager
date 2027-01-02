import { sampleQuery } from "../mocks/desktop";
import { afterEach, expect, test, vi } from "vitest";
import {
  coverUrl,
  pageUrl,
  pageThumbUrl,
  pickThumbWidth,
  pageThumbWidths,
} from "./protocol";

afterEach(() => {
  vi.restoreAllMocks();
});

test.each([
  ["Mozilla/5.0 (Windows NT 10.0; Win64; x64)", "http://benzi.localhost"],
  ["Mozilla/5.0 (X11; Linux x86_64)", "benzi://localhost"],
  ["Mozilla/5.0 (Macintosh; Intel Mac OS X)", "benzi://localhost"],
])("根据平台构造封面和页面 URL", (userAgent, origin) => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
  for (const width of pageThumbWidths) {
    expect(pageThumbUrl(1, 0, "a", width)).toBe(
      `${origin}/thumb/1/0/${width}?v=a${sampleQuery}`,
    );
    expect(pickThumbWidth(width)).toBe(width);
  }
  expect(coverUrl(0, "a")).toBe(`${origin}/cover/0?v=a${sampleQuery}`);
  const rev = "0123456789abcdef".repeat(2);
  expect(pageUrl(12, 0, rev)).toBe(
    `${origin}/page/12/0?v=${rev}${sampleQuery}`,
  );
});

test.each([-1, 0.5, NaN, Infinity, 2 ** 53])("拒绝非法数字 %s", (value) => {
  expect(() => pageThumbUrl(value, 0, "a", 128)).toThrow(RangeError);
  expect(() => pageThumbUrl(1, value, "a", 128)).toThrow(RangeError);
  expect(() => coverUrl(value, "a")).toThrow(RangeError);
  expect(() => pageUrl(value, 0, "a")).toThrow(RangeError);
  expect(() => pageUrl(1, value, "a")).toThrow(RangeError);
});

test.each(["", "a".repeat(33), "AB", "g", "a\n", "a&x=1", "%61"])(
  "拒绝非法修订号 %j",
  (rev) => {
    expect(() => pageThumbUrl(1, 0, rev, 128)).toThrow(TypeError);
    expect(() => coverUrl(1, rev)).toThrow(TypeError);
    expect(() => pageUrl(1, 0, rev)).toThrow(TypeError);
  },
);

test("缩略图向上取档并限制参数", () => {
  expect(pickThumbWidth(1)).toBe(128);
  expect(pickThumbWidth(64.1, 2)).toBe(192);
  expect(pickThumbWidth(129, 2)).toBe(384);
  expect(pickThumbWidth(513)).toBe(512);
  for (const value of [0, -1, NaN, Infinity]) {
    expect(() => pickThumbWidth(value)).toThrow(RangeError);
    expect(() => pickThumbWidth(128, value)).toThrow(RangeError);
  }
  for (const width of [0, 100, 513, NaN, 192.1]) {
    expect(() => pageThumbUrl(1, 0, "a", width)).toThrow(RangeError);
  }
  expect(() => pageThumbUrl(1, 2 ** 32, "a", 128)).toThrow(RangeError);
});
