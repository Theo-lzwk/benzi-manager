import { test, expect } from "vitest";
import { cleanWorkTitle } from "./cleanTitle";
test("净化保留核心标题及无正文时的原文", () => {
  expect(cleanWorkTitle("[作者] (社团) 【特典】 正文 [中国翻訳] [DL版]")).toBe(
    "正文",
  );
  expect(cleanWorkTitle("[示例]")).toBe("[示例]");
});

test("只移除配对的括号并保留未闭合的标题片段", () => {
  expect(cleanWorkTitle("[作者 (社团)] 正文 [未完")).toBe("正文 [未完");
  expect(cleanWorkTitle("正文（未完")).toBe("正文（未完");
});
