import { expect, test } from "vitest";
import { displayPath, displaySize } from "./displays";

test.each([
  ["\\\\?\\X:\\合成目录", "X:\\合成目录"],
  ["\\\\?\\UNC\\sample\\share\\合成目录", "\\\\sample\\share\\合成目录"],
  ["X:\\合成目录", "X:\\合成目录"],
  ["\\\\sample\\share", "\\\\sample\\share"],
  ["\\\\?\\Volume{synthetic}\\", "\\\\?\\Volume{synthetic}\\"],
  ["/synthetic/data", "/synthetic/data"],
  ["", ""],
])("格式化显示路径 %s", (input, expected) => {
  expect(displayPath(input)).toBe(expected);
});

test.each([
  [0, "<0.1 MB"],
  [512, "<0.1 MB"],
  [Math.round(36.4 * 1024 ** 2), "36.4 MB"],
  [1024 ** 3, "1.0 GB"],
] as const)("格式化文件大小 %i", (bytes, expected) => {
  expect(displaySize(bytes)).toBe(expected);
});
