import { expect, test } from "vitest";
import { displayPath } from "./displays";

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
