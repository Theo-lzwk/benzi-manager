import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, it } from "vitest";
import { commands } from "../ipc";
import { createLibraryMock } from "./libraryMock";

let lifetime: AbortController;
beforeEach(() => {
  lifetime = new AbortController();
  mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
});
afterEach(() => {
  lifetime.abort();
  clearMocks();
});

async function enable() {
  const local = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: local.libraryUid,
    enabled: true,
    onScan: false,
    confirmAuto: true,
    rules: { ...local.rules, content: "auto" },
  });
}

it("生成命令与预览库共享正式项、旧建议、常用与移除保护", async () => {
  const workId = 2;
  expect((await commands.readingTagsGet({ workId })).status).toBe("disabled");
  await enable();
  const initial = await commands.readingTagsGet({ workId });
  expect(initial.remaining).toBe(4);
  expect(initial.suggestions.map((s) => s.name)).toEqual(["示例语言"]);
  const candidate = initial.candidates.find((c) => c.name === "示例主题")!;
  expect(candidate.pendingIds).toHaveLength(1);
  const args = {
    workId,
    operationId: "choose",
    revision: initial.revision,
    action: {
      kind: "select" as const,
      action: "addAndFavorite" as const,
      ids: [candidate.id],
    },
  };
  const added = await commands.readingTagsSubmit(args);
  expect(added.snapshot.remaining).toBe(3);
  expect((await commands.readingTagsSubmit(args)).applied).toBe("replay");
  expect(
    (await commands.suggestionsForWork({ workId })).map((s) => s.name),
  ).toEqual(["示例语言"]);
  const settings = await commands.readingTagsManagement();
  expect(settings.targets[0]).toMatchObject({ favorite: true, works: 1 });
  await commands.readingTagsConfigure({
    revision: settings.revision,
    operationId: "configure",
    command: { kind: "configure", mode: "learning", authorized: ["content"] },
  });
  const next = await commands.readingTagsGet({ workId: 1 });
  expect(next.canAutomatic).toBe(true);
  expect(next.formal.some((t) => t.name === "示例主题")).toBe(false);
  const outcome = await commands.readingTagsSubmit({
    workId: 1,
    revision: next.revision,
    operationId: "auto",
    action: { kind: "automatic" },
  });
  expect(outcome.snapshot.formal).toContainEqual(
    expect.objectContaining({ name: "示例主题", source: "rule" }),
  );
  await commands.workRemoveTag({ workId, tagId: settings.targets[0].tag });
  expect((await commands.readingTagsGet({ workId })).canAutomatic).toBe(false);
});

it("过期和伪造请求拒绝，屏蔽只在管理可见", async () => {
  await enable();
  const workId = 1;
  const initial = await commands.readingTagsGet({ workId });
  const args = {
    workId,
    revision: initial.revision,
    operationId: "block",
    action: {
      kind: "select" as const,
      action: "block" as const,
      ids: [initial.candidates[0].id],
    },
  };
  await expect(
    commands.readingTagsSubmit({
      ...args,
      action: { ...args.action, ids: [...args.action.ids, "invalid"] },
    }),
  ).rejects.toMatchObject({ code: "invalid_argument" });
  const { snapshot } = await commands.readingTagsSubmit(args);
  expect(snapshot.remaining).toBe(3);
  expect(snapshot).not.toHaveProperty("blocks");
  expect((await commands.readingTagsGet({ workId: 2 })).remaining).toBe(3);
  expect((await commands.readingTagsManagement()).blocks).toHaveLength(1);
  await expect(
    commands.readingTagsSubmit({ ...args, operationId: "later" }),
  ).rejects.toMatchObject({ code: "conflict" });
});
