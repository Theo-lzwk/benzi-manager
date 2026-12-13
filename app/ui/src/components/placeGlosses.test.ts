import { expect, test } from "vitest";
import { placeGlosses } from "./placeGlosses";

test.each([
  ["右移", 100, 10],
  ["缩小", 78, 8],
  ["隐藏", 60, 0],
] as const)("相邻长注音%s后互不重叠且不越界", (_, limit, size) => {
  const word = { left: 0, right: 30, top: 0, width: 46, size: 10, length: 4 };
  const result = placeGlosses(
    [word, { ...word, left: 30, right: 55, length: 2 }],
    limit,
  );
  expect(result[0]?.size ?? 0).toBe(size);
  expect(result[1]?.size).toBe(size || 10);
  let end = 0;
  for (const box of result) {
    if (!box) continue;
    expect(box.left).toBeGreaterThanOrEqual(end);
    end = box.left + box.width;
    expect(end).toBeLessThanOrEqual(limit);
  }
});

test("下一行独立布局，视口外的词和过宽注音不挤掉可见词", () => {
  const word = { left: 0, right: 30, top: 0, width: 46, size: 10, length: 4 };
  const result = placeGlosses(
    [
      word,
      { ...word, left: 70, right: 85, length: 2 },
      { ...word, top: 22 },
      { ...word, top: 22, width: 120, length: 1 },
    ],
    60,
  );
  expect(result[0]?.left).toBe(0);
  expect(result[1]).toBeUndefined();
  expect(result[2]?.left).toBe(0);
  expect(result[3]).toBeUndefined();
});

test("小数宽度缩小后恰好能放下两条注音时都保留", () => {
  const word = { left: 0, right: 30, top: 0, width: 46.1, size: 10, length: 4 };
  expect(placeGlosses([word, { ...word, left: 30, right: 55 }], 75)).toEqual([
    { left: 0, width: 37, size: 8 },
    { left: 38, width: 37, size: 8 },
  ]);
});
