import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test } from "vitest";
import { createLibraryMock } from "../mocks/libraryMock";
import { sampleLibrary } from "../mocks/desktop";
import { commands } from "./bindings";

beforeEach(() => {
  mockIPC(createLibraryMock(4), { shouldMockEvents: true });
});
afterEach(() => {
  clearMocks();
});

function page(query: string | null, limit = 200, cursor: number | null = null) {
  return commands.tagsCandidates({ namespace: null, query, limit, cursor });
}

test("候选分页保留正式行、原词和别名，换条件或替换同页标签后拒绝旧凭据", async () => {
  const first = await page(null, 2);
  expect(first.items).toHaveLength(2);
  expect(first.next).not.toBeNull();
  const next = await page(null, 2, first.next);
  expect(next.items[0].selection.tagId).not.toBe(
    first.items[0].selection.tagId,
  );
  await expect(page("读", 2, first.next)).rejects.toMatchObject({
    code: "conflict",
  });
  const oldName = await page("示例原作旧称");
  expect(oldName.items[0].usage.aliasOf).toBe("示例原作");
  expect(oldName.items[1].matchedAliases).toEqual(["示例原作旧称"]);
  const raw = await page("haru");
  expect(raw.items[0].matchedRawTags).toEqual(["artist:haru"]);
  expect(raw.items[0].matchedTranslations).toEqual([]);
  expect(raw.items[0].rawTags).toContain("artist:spring");
  expect((await page("泉水")).items).toHaveLength(0);
  await expect(
    commands.workAddExistingTag({
      workId: 1,
      selection: {
        ...first.items[1].selection,
        token: first.items[0].selection.token,
      },
    }),
  ).rejects.toMatchObject({ code: "conflict" });
});

test("选择已有标签只做关联，批量缺一项不部分写入，移除后的否决继续保护", async () => {
  const { selection } = (await page("待读")).items[0];
  await expect(
    commands.worksAddExistingTag({ workIds: [1, 99], selection }),
  ).rejects.toMatchObject({ code: "conflict" });
  expect((await page("待读")).items[0].usage.works).toBe(0);
  const first = await commands.workAddExistingTag({ workId: 1, selection });
  expect(first).toMatchObject({
    source: "manual",
    confirmed: true,
    tag: { id: 3, workCount: 1 },
  });
  await commands.workRemoveTag({ workId: 1, tagId: 3 });
  await expect(commands.tagsDeletePreview(selection)).rejects.toMatchObject({
    code: "conflict",
  });
  const batch = await commands.worksAddExistingTag({
    workIds: [1, 2, 2],
    selection,
  });
  expect(batch).toMatchObject({ id: 3, workCount: 2 });
  expect((await page("待读")).items).toHaveLength(1);
});

test("删除需要当前预检和明确确认，失败不能重放，成功后旧选择也不能复建", async () => {
  const { selection } = (await page("读完")).items[0];
  const canceled = await commands.tagsDeletePreview(selection);
  await expect(
    commands.tagsDelete({ ...canceled, confirmed: false }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    commands.tagsDelete({ ...canceled, confirmed: true }),
  ).rejects.toMatchObject({ code: "conflict" });
  const older = await commands.tagsDeletePreview(selection);
  const latest = await commands.tagsDeletePreview(selection);
  await expect(
    commands.tagsDelete({ ...older, confirmed: true }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    commands.tagsDelete({ ...latest, confirmed: true }),
  ).resolves.toBeNull();
  await expect(
    commands.tagsDelete({ ...latest, confirmed: true }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    commands.workAddExistingTag({ workId: 1, selection }),
  ).rejects.toMatchObject({ code: "conflict" });
  expect((await page("读完")).items).toHaveLength(0);
});

test("翻译命中仍返回原词，规则变化后过期选择不能用于写入", async () => {
  const previous = (await page("示例作者")).items[0].selection;
  await commands.localMappingSave({
    libraryUid: sampleLibrary.libraryUid,
    changes: [
      {
        rawTag: "other:spring",
        action: "map",
        namespace: "author",
        name: "示例作者",
      },
    ],
  });
  const candidates = await page("春天");
  expect(candidates.items).toHaveLength(1);
  expect(candidates.items[0]).toMatchObject({
    matchedName: false,
    matchedRawTags: ["other:spring"],
    matchedTranslations: ["春天"],
    selection: { tagId: 1, name: "示例作者" },
  });
  await expect(
    commands.workAddExistingTag({ workId: 1, selection: previous }),
  ).rejects.toMatchObject({ code: "conflict" });
});

test("候选精确命中不折叠内部空白或假名，规范同名跨分类优先于较热门的子串", async () => {
  for (const name of ["alpha ねこ", "alpha ネコ", "alpha  ネコ 长"]) {
    await commands.workAddTag({ workId: 1, namespace: "personal", name });
  }
  for (const namespace of ["content", "author"] as const) {
    const row = await commands.workAddTag({
      workId: 1,
      namespace,
      name: "ALPHA  ネコ",
    });
    await commands.workRemoveTag({ workId: 1, tagId: row.tag.id });
  }
  const result = await page("\u0085Ａｌｐｈａ　 ﾈｺ　", 5);
  expect(result.items.map((item) => item.matchedExactName)).toEqual([
    true,
    true,
    false,
    false,
    false,
  ]);
  expect(result.items.every((item) => item.matchedName)).toBe(true);
  expect(
    result.items.slice(0, 2).map((item) => item.usage.tag.namespace),
  ).toEqual(["content", "author"]);
  expect((await page("\uFEFFＡｌｐｈａ　 ﾈｺ")).items).toHaveLength(0);
});
