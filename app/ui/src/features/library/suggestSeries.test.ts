import { expect, test } from "vitest";
import { suggestSeries } from "./suggestSeries";
test("清理作者、翻译标记与卷号并提取共同前缀", () => {
  expect(
    suggestSeries([
      "[甲] (社团) 星海 第3話 [中国翻訳]",
      "[乙] 星海 第4話 [DL版]",
    ]),
  ).toEqual(["星海"]);
  expect(suggestSeries(["[甲] 星海 上", "星海 下"])).toEqual(["星海"]);
  expect(suggestSeries(["[作者] 星海 1 [DL版]"])).toEqual(["星海"]);
  expect(suggestSeries(["春日", "星海"])).toEqual([]);
});

test("卷号前的翻译标记和非 BMP 字符不会污染推荐", () => {
  expect(suggestSeries(["星海 [DL版] 1", "星海 [中国翻訳] 2"])).toEqual([
    "星海",
  ]);
  expect(suggestSeries(["𠮷 1", "𠮷 2"])).toEqual(["𠮷"]);
  expect(suggestSeries(["星😀 1", "星😃 2"])).toEqual(["星"]);
});
