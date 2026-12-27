import { describe, expect, it } from "vitest";
import { buildMobileFilterChips, clearMobileFilters } from "./filterChips";

describe("mobile filterChips", () => {
  it("默认值不生成任何条件标签", () => {
    expect(buildMobileFilterChips({})).toEqual([]);
    expect(
      buildMobileFilterChips({
        kind: "",
        status: "ok",
        unrated: false,
        includeTags: [],
        excludeTags: [],
        q: "搜索词",
        sort: "rating",
        desc: false,
        randomSeed: 42,
        seriesId: 3,
        collectionId: 4,
      }),
    ).toEqual([]);
  });

  it("覆盖全部非默认条件，区分包含与排除，缺失标签名使用可辨识占位并可逐项移除", () => {
    const names = new Map<number, string>([
      [11, "中文"],
      [22, "纯爱"],
    ]);
    const initial = {
      q: "关键词",
      sort: "title",
      desc: false,
      kind: "comic",
      status: "all" as const,
      unrated: true,
      ratingMin: 6,
      ratingMax: 9,
      includeTags: [11, 99],
      excludeTags: [22, 88],
    };
    const chips = buildMobileFilterChips(initial, names);
    expect(chips.map((c) => [c.kind, c.label])).toEqual([
      ["condition", "类型：漫画"],
      ["condition", "状态：全部"],
      ["condition", "未评分"],
      ["condition", "评分 ≥ 6"],
      ["condition", "评分 ≤ 9"],
      ["include", "包含：中文"],
      ["include", "包含：Tag #99"],
      ["exclude", "排除：纯爱"],
      ["exclude", "排除：Tag #88"],
    ]);

    // 逐项移除只清除对应字段，不残留隐藏条件
    const afterKind = chips[0].remove(initial);
    expect(afterKind.kind).toBeUndefined();
    expect(afterKind.status).toBe("all");

    const afterStatus = chips[1].remove(initial);
    expect(afterStatus.status).toBeUndefined();

    const afterIncludeOne = chips[5].remove(initial);
    expect(afterIncludeOne.includeTags).toEqual([99]);
    const afterIncludeBoth = buildMobileFilterChips(afterIncludeOne, names)
      .find((c) => c.key === "include:99")!
      .remove(afterIncludeOne);
    expect(afterIncludeBoth.includeTags).toBeUndefined();

    const afterExcludeOne = chips[7].remove(initial);
    expect(afterExcludeOne.excludeTags).toEqual([88]);
    const afterExcludeBoth = buildMobileFilterChips(afterExcludeOne, names)
      .find((c) => c.key === "exclude:88")!
      .remove(afterExcludeOne);
    expect(afterExcludeBoth.excludeTags).toBeUndefined();
  });

  it("失效状态生成状态标签且移除后恢复默认 undefined", () => {
    const chips = buildMobileFilterChips({ status: "missing" });
    expect(chips).toHaveLength(1);
    expect(chips[0].label).toBe("状态：失效");
    expect(chips[0].remove({ status: "missing" })).toEqual({
      status: undefined,
    });
  });

  it("清空筛选仅清空筛选字段并严格保留搜索词、排序、方向、随机种子、系列和合集", () => {
    const cleared = clearMobileFilters({
      q: "合成词",
      sort: "random",
      desc: false,
      randomSeed: 778899,
      seriesId: 5,
      collectionId: 6,
      expandAliases: true,
      kind: "comic",
      status: "all",
      unrated: true,
      ratingMin: 4,
      ratingMax: 8,
      includeTags: [1, 2],
      excludeTags: [3],
    });
    expect(cleared).toEqual({
      q: "合成词",
      sort: "random",
      desc: false,
      randomSeed: 778899,
      seriesId: 5,
      collectionId: 6,
      expandAliases: true,
    });
    expect(buildMobileFilterChips(cleared)).toEqual([]);
  });
});
