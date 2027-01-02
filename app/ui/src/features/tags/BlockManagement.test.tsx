import { StrictMode } from "react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import {
  commands,
  type TagAliasDto,
  type LocalVocabulary,
  type ReadingSettings,
} from "../../ipc";
import { sampleLibrary } from "../../mocks/desktop";
import { createLibraryMock } from "../../mocks/libraryMock";
import { PageContent, type PageMemory } from "../../state/pageMemory";
import { TagSettingsPage } from "./TagSettingsPage";
import * as preview from "./PreviewSession";

const uid = sampleLibrary.libraryUid;
const term = "other:摄影";
const unavailable = {
  code: "io",
  message: "模拟断开",
  detail: null,
  retryable: true,
};
let lifetime: AbortController;
afterEach(() => {
  cleanup();
  lifetime.abort();
  clearMocks();
  localStorage.clear();
  vi.restoreAllMocks();
});

function setup() {
  lifetime = new AbortController();
  mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
}
function show(
  initial: PageMemory["values"] = {
    tagTab: "词库与规则",
    tagDictionary: "屏蔽管理",
  },
) {
  const memory = { values: initial };
  const refreshSuggestions = vi.fn();
  const content = (libraryRevision: number) => (
    <StrictMode>
      <PageContent memory={memory}>
        <TagSettingsPage
          openReadingLink={vi.fn()}
          returnToReading={() => false}
          onFilterTag={vi.fn()}
          libraryRevision={libraryRevision}
          refreshSuggestions={refreshSuggestions}
        />
      </PageContent>
    </StrictMode>
  );
  const view = render(content(0));
  return {
    ...view,
    memory,
    refreshSuggestions,
    refresh: () => view.rerender(content(1)),
  };
}

function button(name: string) {
  return screen.getByRole("button", { name });
}
function click(name: string) {
  fireEvent.click(button(name));
}
async function count(name: string, description: string) {
  await waitFor(() =>
    expect(screen.getByRole("status", { name }).textContent).toBe(description),
  );
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const waiting = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { resolve, reject, waiting };
}

async function seed() {
  const status = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: uid,
    enabled: true,
    onScan: false,
    confirmAuto: true,
    rules: { ...status.rules, content: "auto" },
  });
  for (const [name, action] of [
    ["旅行", "addAndFavorite"],
    ["露营", "ignore"],
    ["摄影", "block"],
  ] as const) {
    const workId = 1;
    const value = await commands.readingTagsGet({ workId });
    await commands.readingTagsSubmit({
      workId,
      operationId: action,
      revision: value.revision,
      action: {
        kind: "select",
        action,
        ids: [value.candidates.find((item) => item.name === name)!.id],
      },
    });
  }
  await commands.localMappingSave({
    libraryUid: uid,
    revision: 0,
    changes: [{ rawTag: term, action: "block", name: null, namespace: null }],
    cancelBatchIds: [],
  });
}

test.each([true, false])(
  "同名两份规则经各自的生成命令解除，先解除标签 %s，不动常用、已有标签或本作忽略",
  async (tagsFirst) => {
    setup();
    await seed();
    const initial = await commands.readingTagsManagement();
    const read = vi.spyOn(commands, "readingTagsManagement");
    const words = vi.spyOn(commands, "localVocabulary");
    const status = vi.spyOn(commands, "localImportStatus");
    const configure = vi.spyOn(commands, "readingTagsConfigure");
    const save = vi.spyOn(commands, "localMappingSave");
    const submit = vi.spyOn(commands, "readingTagsSubmit");
    const clear = vi.spyOn(preview, "invalidatePreview");
    const page = show({ tagTab: "词库与规则", tagDictionary: "名称对照表" });
    await screen.findByRole("table", { name: "次级 Tag 表" });
    expect(read).not.toHaveBeenCalled();
    click("屏蔽管理");
    await count("标签屏蔽", "1 条");
    await count("原词屏蔽", "1 条");
    expect(status).toHaveBeenCalledTimes(1);
    expect(read).toHaveBeenCalledTimes(1);
    expect(words).toHaveBeenCalledTimes(1);
    expect(words).toHaveBeenCalledWith({ libraryUid: uid });
    const clearTags = async () => {
      click("解除屏蔽 摄影");
      click("取消");
      expect(configure).not.toHaveBeenCalled();
      click("解除屏蔽 摄影");
      click("确认解除");
      await count("标签屏蔽", "0 条");
      expect(configure).toHaveBeenCalledExactlyOnceWith({
        revision: initial.revision,
        operationId: expect.any(String),
        command: { kind: "unblock", id: initial.blocks[0].id },
      });
    };
    const clearRaw = async () => {
      click("取消屏蔽 " + term);
      click("取消");
      expect(save).not.toHaveBeenCalled();
      click("取消屏蔽 " + term);
      click("确认取消屏蔽");
      await count("原词屏蔽", "0 条");
      expect(save).toHaveBeenCalledExactlyOnceWith({
        revision: 1,
        libraryUid: uid,
        cancelBatchIds: [],
        changes: [
          { action: "clear", rawTag: term, name: null, namespace: null },
        ],
      });
      await count("标签屏蔽", tagsFirst ? "0 条" : "1 条");
    };
    if (tagsFirst) {
      await clearTags();
      expect(words).toHaveBeenCalledTimes(1);
      expect(read).toHaveBeenCalledTimes(1);
      expect(save).not.toHaveBeenCalled();
      await clearRaw();
    } else {
      await clearRaw();
      expect(configure).not.toHaveBeenCalled();
      await clearTags();
    }
    expect(page.refreshSuggestions).toHaveBeenCalledTimes(2);
    expect(clear).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledTimes(2);
    expect(words).toHaveBeenCalledTimes(2);
    expect(submit).not.toHaveBeenCalled();
    const current = await commands.readingTagsGet({ workId: 1 });
    expect(current.formal.map((tag) => tag.name)).toContain("旅行");
    expect(current.candidates.map((tag) => tag.name)).not.toContain("露营");
    expect(current.candidates.map((tag) => tag.name)).toContain("摄影");
    expect((await commands.readingTagsManagement()).targets).toMatchObject([
      { name: "旅行", favorite: true },
    ]);
    expect(
      (await commands.localVocabulary({ libraryUid: uid })).rows.some(
        (row) => row.status === "blocked",
      ),
    ).toBe(false);
  },
);

test("旧已屏蔽入口、慢读、分开失败与重试，未读回均不显示零条", async () => {
  setup();
  const tagRead = deferred<ReadingSettings>();
  const rawRead = deferred<LocalVocabulary>();
  const read = vi
    .spyOn(commands, "readingTagsManagement")
    .mockReturnValueOnce(tagRead.waiting);
  const words = vi
    .spyOn(commands, "localVocabulary")
    .mockReturnValueOnce(rawRead.waiting);
  const configure = vi.spyOn(commands, "readingTagsConfigure");
  const save = vi.spyOn(commands, "localMappingSave");
  show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
  await waitFor(() => expect(words).toHaveBeenCalledTimes(1));
  expect(screen.queryByRole("button", { name: /^按(原词|标签)$/ })).toBeNull();
  await count("原词屏蔽", "读取中");
  await count("标签屏蔽", "读取中");
  await act(async () => {
    tagRead.reject(unavailable);
    rawRead.reject(unavailable);
  });
  await count("标签屏蔽", "读取失败");
  await count("原词屏蔽", "读取失败");
  expect(screen.queryByText("0 条")).toBeNull();
  click("重试读取阅读设置");
  await count("标签屏蔽", "0 条");
  expect(words).toHaveBeenCalledTimes(1);
  click("重试读取次级 Tag 表");
  await count("原词屏蔽", "0 条");
  expect(read).toHaveBeenCalledTimes(2);
  expect(words).toHaveBeenCalledTimes(2);
  expect(configure).not.toHaveBeenCalled();
  expect(save).not.toHaveBeenCalled();
});

test("统一筛选、翻页，总数不随匹配数变化，回到词库仍可独立筛选", async () => {
  setup();
  const base = await commands.readingTagsManagement();
  const raw = (await commands.localVocabulary({ libraryUid: uid })).rows[0];
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue({
    ...base,
    blocks: Array.from({ length: 34 }, (_, i) => ({
      key: i ? "摄影" + i : "观星",
      namespace: "content",
      tag: null,
      id: i + 1,
    })),
  });
  vi.spyOn(commands, "localVocabulary").mockResolvedValue({
    revision: 2,
    cancellableBatchIds: [],
    rows: Array.from({ length: 52 }, (_, i) => ({
      ...raw,
      target: null,
      name: "",
      candidates: [],
      translation: null,
      rawTag: i ? "artist:略图" + i : term,
      status: "blocked",
    })),
  });
  show();
  await count("标签屏蔽", "34 条");
  await count("原词屏蔽", "52 条");
  const search = screen.getByLabelText("查找屏蔽记录");
  fireEvent.change(search, { target: { value: "摄影" } });
  expect(screen.getByText("显示 32 / 34 项")).toBeTruthy();
  click("加载更多屏蔽记录");
  expect(button("解除屏蔽 摄影33")).toBeTruthy();
  expect(button("取消屏蔽 " + term)).toBeTruthy();
  expect(screen.getByText("显示 34 / 34 项")).toBeTruthy();
  fireEvent.change(search, { target: { value: "略图" } });
  expect(screen.getByText("显示 32 / 51 项")).toBeTruthy();
  click("加载更多屏蔽记录");
  expect(screen.getByText("显示 51 / 51 项")).toBeTruthy();
  expect(button("取消屏蔽 artist:略图51")).toBeTruthy();
  await count("标签屏蔽", "34 条");
  await count("原词屏蔽", "52 条");
  click("Tag管理");
  click("更多规则");
  click("次级 Tag");
  expect(await screen.findByLabelText("查找原名称或显示名称")).toHaveProperty(
    "value",
    "",
  );
});

test("外部刷新使旧读取失效，两份迟到的非空快照不会覆盖新空表", async () => {
  setup();
  await seed();
  const stale = await commands.readingTagsManagement();
  const staleWords = await commands.localVocabulary({ libraryUid: uid });
  const tags = deferred<ReadingSettings>();
  const raw = deferred<LocalVocabulary>();
  const read = vi
    .spyOn(commands, "readingTagsManagement")
    .mockReturnValueOnce(tags.waiting)
    .mockResolvedValueOnce({ ...stale, blocks: [], revision: "fresh" });
  const words = vi
    .spyOn(commands, "localVocabulary")
    .mockReturnValueOnce(raw.waiting)
    .mockResolvedValueOnce({ ...staleWords, rows: [], revision: 9 });
  const page = show();
  await waitFor(() => expect(words).toHaveBeenCalledOnce());
  page.refresh();
  await count("原词屏蔽", "0 条");
  await count("标签屏蔽", "0 条");
  await act(async () => {
    tags.resolve(stale);
    raw.resolve(staleWords);
  });
  await count("原词屏蔽", "0 条");
  await count("标签屏蔽", "0 条");
  expect(read).toHaveBeenCalledTimes(2);
  expect(words).toHaveBeenCalledTimes(2);
});

test.each(["批次", "修订"])(
  "确认前原词%s变化，旧确认失效，按最新名单重新核对",
  async (which) => {
    setup();
    await seed();
    const current = await commands.localVocabulary({ libraryUid: uid });
    const next =
      which === "批次"
        ? { ...current, cancellableBatchIds: [11, 17] }
        : { ...current, revision: 45 };
    vi.spyOn(commands, "localVocabulary")
      .mockResolvedValueOnce(current)
      .mockResolvedValueOnce(next);
    const save = vi.spyOn(commands, "localMappingSave").mockResolvedValue([]);
    const view = show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
    await count("原词屏蔽", "1 条");
    click("取消屏蔽 " + term);
    expect(button("确认取消屏蔽")).toBeTruthy();
    view.refresh();
    await screen.findByRole("dialog", { name: "原词规则已变化" });
    expect(screen.queryByRole("button", { name: "确认取消屏蔽" })).toBeNull();
    click("返回核对");
    expect(save).not.toHaveBeenCalled();
    if (which === "批次")
      localStorage.setItem(
        "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
        "true",
      );
    click("取消屏蔽 " + term);
    if (which === "批次") {
      expect(screen.getByText(/同时取消 2 个未完成的批次/)).toBeTruthy();
      expect(screen.queryByLabelText("当前资料库同类操作不再提醒")).toBeNull();
    }
    click("确认取消屏蔽");
    await waitFor(() =>
      expect(save).toHaveBeenCalledExactlyOnceWith({
        libraryUid: uid,
        revision: next.revision,
        changes: [
          { action: "clear", rawTag: term, name: null, namespace: null },
        ],
        cancelBatchIds: next.cancellableBatchIds,
      }),
    );
  },
);

test.each(["回执", "断开"])(
  "单项免确认返回%s前换到同名同号新库，旧写入不更新新名单或跳过新库确认",
  async (outcome) => {
    setup();
    await seed();
    const other = "b".repeat(32);
    const current = await commands.localImportStatus();
    vi.spyOn(commands, "localImportStatus")
      .mockResolvedValueOnce(current)
      .mockResolvedValueOnce({ ...current, libraryUid: other });
    const late =
      deferred<Awaited<ReturnType<typeof commands.localMappingSave>>>();
    const save = vi
      .spyOn(commands, "localMappingSave")
      .mockReturnValueOnce(late.waiting);
    const read = vi.spyOn(commands, "localVocabulary");
    localStorage.setItem(
      "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
      "true",
    );
    const first = show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
    await count("原词屏蔽", "1 条");
    click("取消屏蔽 " + term);
    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    expect(save.mock.calls[0][0].libraryUid).toBe(uid);
    first.unmount();
    const second = show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
    await count("原词屏蔽", "1 条");
    await act(async () => {
      if (outcome === "断开") late.reject(unavailable);
      else late.resolve([]);
    });
    expect(first.refreshSuggestions).not.toHaveBeenCalled();
    expect(second.refreshSuggestions).not.toHaveBeenCalled();
    expect(read.mock.calls.map(([entry]) => entry.libraryUid)).toEqual([
      uid,
      other,
    ]);
    click("取消屏蔽 " + term);
    expect(button("确认取消屏蔽")).toBeTruthy();
    expect(save).toHaveBeenCalledOnce();
    click("取消");
  },
);

test("原词免确认回执前来回切换保持写入锁，失败不重发，读回新修订才确认下一条", async () => {
  setup();
  await seed();
  const current = await commands.localVocabulary({ libraryUid: uid });
  vi.spyOn(commands, "localVocabulary")
    .mockResolvedValueOnce(current)
    .mockResolvedValueOnce({ ...current, revision: 17 });
  const late =
    deferred<Awaited<ReturnType<typeof commands.localMappingSave>>>();
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockReturnValueOnce(late.waiting)
    .mockResolvedValueOnce([]);
  localStorage.setItem(
    "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
    "true",
  );
  show();
  await count("原词屏蔽", "1 条");
  click("取消屏蔽 " + term);
  expect(button("取消屏蔽 " + term)).toHaveProperty("disabled", true);
  await act(async () => late.reject(unavailable));
  await count("原词屏蔽", "1 条");
  expect(save).toHaveBeenCalledOnce();
  click("取消屏蔽 " + term);
  await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
  expect(save.mock.calls.map(([entry]) => entry.revision)).toEqual([1, 17]);
});

test("标签提交失败保留操作号，重试时迟到的核对失败不重开旧确认或改原词", async () => {
  setup();
  await seed();
  const current = await commands.readingTagsManagement();
  const old = deferred<ReadingSettings>();
  vi.spyOn(commands, "readingTagsManagement")
    .mockResolvedValueOnce(current)
    .mockReturnValueOnce(old.waiting);
  const configure = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockRejectedValueOnce(unavailable);
  const words = vi.spyOn(commands, "localVocabulary");
  const save = vi.spyOn(commands, "localMappingSave");
  show();
  await count("标签屏蔽", "1 条");
  click("解除屏蔽 摄影");
  click("确认解除");
  await screen.findByRole("button", { name: "重试提交" });
  click("重试提交");
  await count("标签屏蔽", "0 条");
  await act(async () => old.reject(unavailable));
  await count("原词屏蔽", "1 条");
  expect(configure).toHaveBeenCalledTimes(2);
  expect(configure.mock.calls[0][0]).toEqual(configure.mock.calls[1][0]);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(words).toHaveBeenCalledOnce();
  expect(save).not.toHaveBeenCalled();
});

test("免确认首笔拒绝后的同点连击不补交，键盘可独立重试", async () => {
  setup();
  await seed();
  localStorage.setItem(
    "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
    "true",
  );
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockRejectedValueOnce(unavailable);
  const words = vi.spyOn(commands, "localVocabulary");
  show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
  await count("原词屏蔽", "1 条");
  const target = button("取消屏蔽 " + term);
  function tap(detail: number) {
    const pointer = { clientX: 750, clientY: 370, detail };
    fireEvent.mouseDown(target, pointer);
    fireEvent.mouseUp(target, pointer);
    return fireEvent.click(target, pointer);
  }
  tap(1);
  await waitFor(() => expect(words).toHaveBeenCalledTimes(2));
  await count("原词屏蔽", "1 条");
  expect(tap(2)).toBe(false);
  expect(save).toHaveBeenCalledOnce();
  fireEvent.click(target);
  await count("原词屏蔽", "0 条");
  expect(save).toHaveBeenCalledTimes(2);
  expect(save.mock.calls[1]).toEqual(save.mock.calls[0]);
});

test("未决时跨页重挂，成功后等读回才接受新动作，不能重放旧修订", async () => {
  setup();
  await seed();
  const other = "artist:青山";
  await commands.localMappingSave({
    libraryUid: uid,
    revision: 1,
    cancelBatchIds: [],
    changes: [{ action: "block", name: null, namespace: null, rawTag: other }],
  });
  const write = deferred<void>();
  const read = deferred<void>();
  const send = commands.localMappingSave;
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockImplementationOnce(async (args) => {
      await write.waiting;
      return send(args);
    });
  localStorage.setItem(
    "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
    "true",
  );
  show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
  await count("原词屏蔽", "2 条");
  click("取消屏蔽 " + term);
  click("阅读中标签");
  await screen.findByText("本库阅读模式");
  click("词库与规则");
  await count("原词屏蔽", "2 条");
  const second = button("取消屏蔽 " + other);
  expect(second).toHaveProperty("disabled", true);
  const load = commands.localVocabulary;
  vi.spyOn(commands, "localVocabulary").mockImplementationOnce(async (args) => {
    await read.waiting;
    return load(args);
  });
  await act(async () => write.resolve());
  await count("原词屏蔽", "读取中");
  expect(second).toHaveProperty("disabled", false);
  fireEvent.click(second);
  await act(async () => read.resolve());
  await count("原词屏蔽", "1 条");
  expect(save).toHaveBeenCalledOnce();
  expect(button("取消屏蔽 " + other)).toBe(second);
  fireEvent.click(second);
  await count("原词屏蔽", "0 条");
  expect(save.mock.calls.map(([args]) => args.revision)).toEqual([2, 3]);
});

test.each([
  ["conflict", false],
  ["permission_denied", false],
  ["invalid_argument", false],
  ["internal", true],
  ["parse_failed", true],
] as const)(
  "标签解除不可重试 %s，核对期间不可提交，旧预览失效 %s",
  async (code, expired) => {
    setup();
    await seed();
    const settings = await commands.readingTagsManagement();
    const fresh = deferred<ReadingSettings>();
    vi.spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(settings)
      .mockReturnValueOnce(fresh.waiting);
    const configure = vi
      .spyOn(commands, "readingTagsConfigure")
      .mockRejectedValueOnce({ ...unavailable, code, retryable: false });
    const invalidate = vi.spyOn(preview, "invalidatePreview");
    show();
    await count("标签屏蔽", "1 条");
    click("解除屏蔽 摄影");
    expect(screen.getByText("不影响按原词设置的屏蔽。")).toBeTruthy();
    click("确认解除");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(button("解除屏蔽 摄影")).toHaveProperty("disabled", true);
    await act(async () =>
      fresh.resolve({ ...settings, revision: "refreshed" }),
    );
    click("解除屏蔽 摄影");
    click("取消");
    expect(configure).toHaveBeenCalledOnce();
    expect(invalidate).toHaveBeenCalledTimes(Number(expired));
    click("取消屏蔽 " + term);
    expect(screen.getByText(/不影响按标签设置的屏蔽/)).toBeTruthy();
    click("取消");
  },
);

test("原词未决时推迟在线对照，核实共享修订后才允许继续阅读操作", async () => {
  setup();
  await seed();
  const release = deferred<void>();
  const read = deferred<ReadingSettings>();
  const current = await commands.readingTagsManagement();
  const load = vi
    .spyOn(commands, "readingTagsManagement")
    .mockResolvedValue(current);
  const save = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockResolvedValue({ ...current, revision: "done" });
  const online = vi.spyOn(commands, "onlineTagsMapList").mockResolvedValue([]);
  vi.spyOn(commands, "localMappingSave").mockImplementationOnce(async () => {
    await release.waiting;
    return [];
  });
  localStorage.setItem(
    "benzi.ui.ruleConfirm." + uid + ".clear.取消屏蔽",
    "true",
  );
  show({ tagTab: "词库与规则", tagDictionary: "已屏蔽" });
  await count("原词屏蔽", "1 条");
  click("取消屏蔽 " + term);
  click("在线对照");
  expect(screen.getByText(/完成后将读取在线对照/)).toBeTruthy();
  expect(online).not.toHaveBeenCalled();
  click("屏蔽管理");
  await count("标签屏蔽", "1 条");
  expect(button("解除屏蔽 摄影")).toHaveProperty("disabled", true);
  click("阅读中标签");
  await screen.findByText("本库阅读模式");
  expect(button("取消常用 旅行")).toHaveProperty("disabled", true);
  fireEvent.click(screen.getByLabelText("常用优先"));
  expect(button("保存阅读设置")).toHaveProperty("disabled", true);
  load.mockReturnValueOnce(read.waiting);
  await act(async () => release.resolve());
  expect(button("保存阅读设置")).toHaveProperty("disabled", true);
  expect(save).not.toHaveBeenCalled();
  await act(async () => read.resolve({ ...current, revision: "new" }));
  click("沿用草稿中可用的设置");
  click("保存阅读设置");
  click("确认保存");
  await waitFor(() =>
    expect(save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ revision: "new" }),
    ),
  );
  click("词库与规则");
  click("在线对照");
  await waitFor(() => expect(online).toHaveBeenCalled());
});

test("屏蔽名单区分 IP 来源、其他名字和模糊关键词，同名不同来源及原始解除目标均保留", async () => {
  setup();
  const source = await commands.readingTagsManagement();
  const raw = (await commands.localVocabulary({ libraryUid: uid })).rows[0];
  const tag = {
    id: 902,
    namespace: "ip" as const,
    name: "state of play: the game",
    workCount: 1,
  };
  const original = "parody:night sky";
  const terms = [
    { ...raw, status: "blocked" as const, rawTag: original, target: tag },
    {
      ...raw,
      status: "blocked" as const,
      namespace: "ip" as const,
      rawTag: "parody:other title",
      name: "",
      target: null,
    },
    {
      ...raw,
      status: "blocked" as const,
      namespace: null,
      rawTag: "other:word",
      name: "",
      target: null,
    },
  ];
  vi.spyOn(commands, "localVocabulary").mockResolvedValue({
    revision: 7,
    cancellableBatchIds: [],
    rows: terms,
  });
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue({
    ...source,
    blocks: [
      { id: 51, tag: 902, key: "state of play: the game", namespace: "ip" },
      { id: 52, tag: null, key: "ip:lost title", namespace: "ip" },
    ],
  });
  vi.spyOn(commands, "tagsCandidates").mockResolvedValue({
    items: [
      {
        usage: {
          tag,
          works: 1,
          ipNames: null,
          aliasOf: null,
          aliases: [
            {
              id: 1,
              pattern: "myterm",
              namespace: tag.namespace,
              name: tag.name,
            },
            {
              id: 2,
              pattern: "MyTerm",
              namespace: tag.namespace,
              name: tag.name,
            },
            {
              id: 3,
              pattern: original,
              namespace: tag.namespace,
              name: tag.name,
            },
            {
              id: 4,
              pattern: tag.name,
              namespace: tag.namespace,
              name: tag.name,
            },
          ],
          otherNames: [
            "ip:night sky",
            "other title",
            "MYTERM",
            "myterm",
            "other title",
            "Other Title",
          ],
        },
        rawTags: [original, "ip:night sky", "other:night sky"],
        matchedName: false,
        matchedExactName: false,
        matchedAliases: [],
        matchedRawTags: [],
        matchedTranslations: [],
        selection: {
          tagId: tag.id,
          name: tag.name,
          namespace: tag.namespace,
          token: "checked-ip",
        },
      },
    ],
    next: null,
  });
  const write = vi.spyOn(commands, "readingTagsConfigure");
  const save = vi.spyOn(commands, "localMappingSave");
  show();
  await screen.findByText("显示 4 / 4 项");
  const row = button("IP：State of Play: the Game 的写法");
  const summary = row.querySelector("small")!;
  expect(summary.title).toBe(
    "parody:Night Sky | ip:Night Sky | other:Night Sky | myterm | MyTerm | Other Title | MYTERM | Other Title",
  );
  expect(summary.textContent).toBe(summary.title);
  expect(button("IP：parody:Other Title 的写法")).toBeTruthy();
  expect(button("未分类：other:word 的写法")).toBeTruthy();
  expect(button("IP：ip:Lost Title 的写法")).toBeTruthy();
  fireEvent.click(row);
  const detail = (label: string) =>
    screen.getByText(label).nextElementSibling?.textContent;
  expect(detail("其他名字")).toBe(
    "Ip:Night Sky | Other Title | MYTERM | Other Title",
  );
  expect(detail("模糊关键词")).toBe(
    "myterm | MyTerm | " + original + " | " + tag.name,
  );
  expect(detail("次级 Tag")).toContain("Night Sky");
  expect(
    screen.getByText("次级 Tag").nextElementSibling?.querySelectorAll("small")
      .length,
  ).toBe(3);
  expect(button("取消屏蔽 " + original)).toBeTruthy();
  expect(button("解除屏蔽 state of play: the game")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("查找屏蔽记录"), {
    target: { value: "other title" },
  });
  await screen.findByText("显示 2 / 2 项");
  expect(button("取消屏蔽 " + original)).toBeTruthy();
  expect(save).not.toHaveBeenCalled();
  expect(write).not.toHaveBeenCalled();
});

test("正式目标合组使用 ID，关联未屏蔽写法只作说明，独立项按规则身份恢复", async () => {
  setup();
  const source = await commands.readingTagsManagement();
  const word = (await commands.localVocabulary({ libraryUid: uid })).rows[0];
  const target = {
    id: 900,
    name: "旅行",
    namespace: "content" as const,
    workCount: 1,
  };
  const second = { ...target, id: 901, namespace: "author" as const };
  const data: LocalVocabulary = {
    revision: 9,
    cancellableBatchIds: [],
    rows: [
      { ...word, status: "blocked", target, rawTag: "other:漫游" },
      { ...word, status: "mapped", target, rawTag: "other:出游" },
      { ...word, status: "blocked", target: second, rawTag: "artist:旅行" },
      {
        ...word,
        status: "blocked",
        target: null,
        name: "旅行",
        rawTag: "other:旅行",
        candidates: [target, second],
      },
    ],
  };
  const raw = vi.spyOn(commands, "localVocabulary").mockResolvedValue(data);
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue({
    ...source,
    blocks: [
      { tag: 900, id: 81, key: "旅行", namespace: "content" },
      { tag: null, id: 82, key: "旅行", namespace: "content" },
      { tag: 901, id: 83, key: "旅行", namespace: "author" },
    ],
  });
  const candidate = (
    tag: typeof target | typeof second,
    rawTags: string[],
    patterns: TagAliasDto[],
  ) => ({
    usage: {
      tag,
      aliases: patterns,
      works: 1,
      otherNames: [],
      ipNames: null,
      aliasOf: null,
    },
    rawTags,
    matchedName: false,
    matchedExactName: false,
    matchedAliases: [],
    matchedRawTags: [],
    matchedTranslations: [],
    selection: {
      name: tag.name,
      namespace: tag.namespace,
      tagId: tag.id,
      token: "example-" + tag.id,
    },
  });
  const aliases = vi
    .spyOn(commands, "tagsCandidates")
    .mockRejectedValueOnce(unavailable)
    .mockResolvedValueOnce({ items: [], next: 3 })
    .mockResolvedValueOnce({ items: [], next: 4 })
    .mockResolvedValueOnce({ items: [candidate(second, [], [])], next: 7 })
    .mockRejectedValueOnce(unavailable)
    .mockResolvedValueOnce({ items: [], next: 8 })
    .mockResolvedValueOnce({ items: [], next: 9 })
    .mockResolvedValueOnce({ items: [candidate(second, [], [])], next: 10 })
    .mockResolvedValueOnce({
      items: [
        candidate(
          target,
          ["other:漫游", "other:出游"],
          [{ id: 6, namespace: "content", name: "旅行", pattern: "周游" }],
        ),
      ],
      next: null,
    });
  const save = vi.spyOn(commands, "localMappingSave");
  const configure = vi.spyOn(commands, "readingTagsConfigure");
  show();
  await count("标签屏蔽", "3 条");
  await count("原词屏蔽", "3 条");
  const query = screen.getByLabelText("查找屏蔽记录");
  const retry = await screen.findByRole("button", {
    name: "重试读取正式标签写法",
  });
  await screen.findByText("显示 6 / 6 项");
  expect(
    screen.getByRole("button", { name: "取消屏蔽 artist:旅行" }),
  ).toBeTruthy();
  expect(screen.queryByRole("button", { name: "1 部" })).toBeNull();
  fireEvent.click(retry);

  const next = await screen.findByRole("button", { name: "继续核对写法" });
  expect(aliases).toHaveBeenCalledTimes(4);
  fireEvent.click(next);
  const retryPage = await screen.findByRole("button", {
    name: "重试读取正式标签写法",
  });
  expect(screen.queryByRole("button", { name: "1 部" })).toBeNull();
  expect(save).not.toHaveBeenCalled();
  expect(configure).not.toHaveBeenCalled();
  fireEvent.click(retryPage);
  fireEvent.click(await screen.findByRole("button", { name: "继续核对写法" }));
  await screen.findByText("显示 5 / 5 项");
  expect(screen.getAllByRole("button", { name: "1 部" })).toHaveLength(2);
  expect(
    button("取消屏蔽 artist:旅行")
      .closest("tr")
      ?.querySelector(".library-link"),
  ).toBeNull();
  fireEvent.change(query, { target: { value: "周游" } });
  await screen.findByText("显示 1 / 1 项");
  click("内容：旅行 的写法");
  expect(
    screen.getByText("次级 Tag").nextElementSibling?.textContent,
  ).toContain("出游");
  expect(button("取消屏蔽 other:漫游")).toBeTruthy();
  expect(button("解除屏蔽 旅行")).toBeTruthy();
  expect(
    screen.queryByRole("button", { name: "取消屏蔽 other:出游" }),
  ).toBeNull();
  expect(
    screen.queryByRole("button", { name: "取消屏蔽 artist:旅行" }),
  ).toBeNull();
  expect(
    screen.queryByRole("button", { name: "取消屏蔽 other:旅行" }),
  ).toBeNull();
  expect(aliases.mock.calls.map(([request]) => request.cursor)).toEqual([
    null,
    null,
    3,
    4,
    7,
    null,
    8,
    9,
    10,
  ]);
  expect(aliases).toHaveBeenLastCalledWith({
    namespace: null,
    query: null,
    cursor: 10,
    limit: 200,
  });
  expect(raw).toHaveBeenCalledTimes(1);
  expect(save).not.toHaveBeenCalled();
  expect(configure).not.toHaveBeenCalled();
});

test.each(["标签", "原词"] as const)(
  "仅%s读取失败时，另一边显示真实操作，单独重试不续写",
  async (which) => {
    setup();
    await seed();
    const read = vi.spyOn(commands, "readingTagsManagement");
    const terms = vi.spyOn(commands, "localVocabulary");
    if (which === "标签") read.mockRejectedValueOnce(unavailable);
    else terms.mockRejectedValueOnce(unavailable);
    const save = vi.spyOn(commands, "localMappingSave");
    const configure = vi.spyOn(commands, "readingTagsConfigure");
    show();
    const retry = await screen.findByRole("button", {
      name: which === "标签" ? "重试读取阅读设置" : "重试读取次级 Tag 表",
    });
    const alt = which === "标签" ? "取消屏蔽 " + term : "解除屏蔽 摄影";
    fireEvent.click(await screen.findByRole("button", { name: alt }));
    click("取消");
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(retry);
    await count("标签屏蔽", "1 条");
    await count("原词屏蔽", "1 条");
    expect(button("取消屏蔽 " + term)).toBeTruthy();
    expect(button("解除屏蔽 摄影")).toBeTruthy();
    expect(save).not.toHaveBeenCalled();
    expect(configure).not.toHaveBeenCalled();
    expect(terms).toHaveBeenCalledTimes(which === "原词" ? 2 : 1);
    expect(read).toHaveBeenCalledTimes(which === "标签" ? 2 : 1);
  },
);
