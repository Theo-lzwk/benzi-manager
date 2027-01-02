import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { commands, type ReadingSettings } from "../../ipc";
import { BlockManagement } from "./BlockManagement";
import { ReadingManagement } from "./ReadingManagement";
import { ReadingMapping } from "./ReadingMapping";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
});

function state(): ReadingSettings {
  return {
    mode: "learning",
    authorized: [],
    revision: "a1",
    rules: {
      archives: false,
      author: "pending",
      circle: "skip",
      ip: "auto",
      character: "pending",
      language: "skip",
      content: "auto",
      attribute: "pending",
    },
    targets: [
      {
        tag: 3,
        name: "山海",
        namespace: "content",
        favorite: false,
        silenced: true,
        works: 4,
      },
    ],
    blocks: [{ id: 5, tag: 3, namespace: "content", key: "山海" }],
    replay: false,
  };
}
function show(blocks = false) {
  const props = {
    revision: 1,
    openDictionary: vi.fn(),
    openRules: vi.fn(),
    changed: vi.fn(),
  };
  const content = (revision: number) =>
    blocks ? (
      <BlockManagement
        raw={{
          onFilterTag: vi.fn(),
          rows: [],
          busy: false,
          direct: false,
          ready: true,
          clear: vi.fn(),
        }}
        rawFailed={false}
        rawIssue={null}
        changed={props.changed}
        revision={revision}
      />
    ) : (
      <ReadingManagement {...props} revision={revision} />
    );
  const view = render(content(1));
  function refresh() {
    view.rerender(content(2));
  }
  return { ...view, ...props, refresh };
}
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

function delayedSettings<T = ReadingSettings>() {
  let finish!: (value: T) => void;
  let fail!: (reason: Error) => void;
  const waiting = new Promise<T>((resolve, reject) => {
    finish = resolve;
    fail = reject;
  });
  return { waiting, finish, fail };
}

test("阅读模式需单独授权，只提交本库可用交集，改手动撤权不影响导入", async () => {
  const initial = state();
  const curated = {
    ...initial,
    mode: "curated" as const,
    authorized: ["content" as const],
    revision: "a2",
  };
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue(initial);
  const save = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockResolvedValueOnce(curated)
    .mockResolvedValueOnce({ ...initial, mode: "manual", revision: "a3" });
  const imported = vi.spyOn(commands, "localImportSave");
  const page = show();
  expect(await screen.findByLabelText("学习")).toHaveProperty("checked", true);
  expect(screen.getByText(/无自动采纳分类/)).toBeTruthy();
  expect(screen.getByLabelText("授权作者")).toHaveProperty("disabled", true);
  expect(screen.getByLabelText("授权社团")).toHaveProperty("disabled", true);
  fireEvent.click(screen.getByLabelText("常用优先"));
  fireEvent.click(screen.getByLabelText("授权内容"));
  click("保存阅读设置");
  expect(screen.getByText(/不自动采纳：作者、社团、原作/)).toBeTruthy();
  expect(save).not.toHaveBeenCalled();
  click("取消");
  click("保存阅读设置");
  click("确认保存");
  await screen.findByText("自动采纳分类：内容。");
  expect(save.mock.calls[0][0]).toMatchObject({
    revision: "a1",
    command: { kind: "configure", mode: "curated", authorized: ["content"] },
  });
  fireEvent.click(screen.getByLabelText("手动"));
  expect(screen.getByLabelText("授权内容")).toHaveProperty("disabled", true);
  click("保存阅读设置");
  click("确认保存");
  await screen.findByText("当前 · 手动");
  expect(save.mock.calls[1][0]).toMatchObject({
    revision: "a2",
    command: { kind: "configure", mode: "manual", authorized: [] },
  });
  click("前往自动打 Tag");
  expect(page.openRules).toHaveBeenCalledTimes(1);
  expect(imported).not.toHaveBeenCalled();
});

test("不再提示可设常用、取消常用，解除本库屏蔽不修改本作或其他否决", async () => {
  const base = state();
  const favorite = {
    ...base,
    revision: "a2",
    targets: [{ ...base.targets[0], favorite: true }],
  };
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue(base);
  const save = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockResolvedValueOnce(favorite)
    .mockResolvedValueOnce({ ...base, revision: "a3" })
    .mockResolvedValueOnce({ ...base, blocks: [], revision: "a4" });
  const write = vi.spyOn(commands, "readingTagsSubmit");
  const page = show();
  await screen.findByText(/主动选择 4 部 · 不再提示 · 已屏蔽/);
  click("设为常用 山海");
  click("确认设为常用");
  await screen.findByText(/常用 · 不再提示 · 已屏蔽/);
  click("取消常用 山海");
  click("确认取消常用");
  await screen.findByRole("button", { name: "设为常用 山海" });
  click("屏蔽管理");
  expect(page.openDictionary).toHaveBeenCalledWith("屏蔽管理");
  page.unmount();
  vi.mocked(commands.readingTagsManagement).mockResolvedValueOnce({
    ...base,
    revision: "a3",
  });
  const blocks = show(true);
  await screen.findByRole("button", { name: "解除屏蔽 山海" });
  click("解除屏蔽 山海");
  expect(screen.getByText(/解除本作忽略和移除记录/)).toBeTruthy();
  click("确认解除");
  await screen.findByText("暂无屏蔽记录。");
  expect(save.mock.calls.map(([item]) => item.command)).toEqual([
    { kind: "favorite", tag: 3, value: true },
    { kind: "favorite", tag: 3, value: false },
    { kind: "unblock", id: 5 },
  ]);
  expect(write).not.toHaveBeenCalled();
  expect(page.changed).not.toHaveBeenCalled();
  expect(blocks.changed).toHaveBeenCalledTimes(1);
  expect(save.mock.calls[2][0].revision).toBe("a3");
});

test("操作失败按原号重试，标签搜索按本库目标发送，重放同步最新设置", async () => {
  const base = state();
  vi.spyOn(commands, "readingTagsManagement").mockResolvedValue(base);
  vi.spyOn(commands, "tagsList").mockResolvedValue([
    { id: 8, name: "观星", namespace: "content", workCount: 2 },
  ]);
  const save = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockRejectedValueOnce(new Error())
    .mockResolvedValueOnce({
      ...base,
      replay: true,
      revision: "a2",
      targets: [{ ...base.targets[0], tag: 8, name: "观星", favorite: true }],
    });
  show();
  fireEvent.change(await screen.findByLabelText("查找本库标签"), {
    target: { value: "观星" },
  });
  await screen.findByRole("button", { name: "设为常用 观星" });
  click("设为常用 观星");
  click("确认设为常用");
  await screen.findByRole("button", { name: "重试提交" });
  click("重试提交");
  await screen.findByRole("button", { name: "取消常用 观星" });
  expect(save.mock.calls[0][0]).toMatchObject({
    command: { kind: "favorite", tag: 8, value: true },
  });
  expect(save.mock.calls[0][0]).toEqual(save.mock.calls[1][0]);
});

async function failedFavorite() {
  const base = state();
  const old = delayedSettings();
  const load = vi
    .spyOn(commands, "readingTagsManagement")
    .mockResolvedValueOnce(base)
    .mockReturnValueOnce(old.waiting);
  const save = vi
    .spyOn(commands, "readingTagsConfigure")
    .mockRejectedValueOnce(new Error());
  const view = show();
  await screen.findByRole("button", { name: "设为常用 山海" });
  click("设为常用 山海");
  click("确认设为常用");
  await screen.findByRole("button", { name: "重试提交" });
  await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  return { base, old, load, save, view };
}

test.each(["成功", "失败"])(
  "原号重试已同步常用，失败触发的旧重读迟到%s不回退",
  async (result) => {
    const { base, old, save } = await failedFavorite();
    save.mockResolvedValueOnce({
      ...base,
      replay: true,
      revision: "a2",
      targets: [{ ...base.targets[0], favorite: true }],
    });
    click("重试提交");
    await screen.findByRole("button", { name: "取消常用 山海" });
    await act(async () => {
      if (result === "成功") old.finish(base);
      else old.fail(new Error());
      await old.waiting.catch(() => {});
    });
    expect(screen.getByRole("button", { name: "取消常用 山海" })).toBeTruthy();
    expect(save.mock.calls[0][0]).toEqual(save.mock.calls[1][0]);
  },
);

test("重试中旧读取不能关闭确认，连点和取消均不重复写入", async () => {
  const { base, old, save } = await failedFavorite();
  const retry = delayedSettings();
  save.mockReturnValueOnce(retry.waiting);
  click("重试提交");
  click("重试提交");
  click("取消");
  await act(async () =>
    old.finish({ ...base, revision: "stale", mode: "manual" }),
  );
  expect(screen.getByRole("button", { name: "重试提交" })).toHaveProperty(
    "disabled",
    true,
  );
  expect(save).toHaveBeenCalledTimes(2);
  await act(async () =>
    retry.finish({
      ...base,
      revision: "new",
      targets: [{ ...base.targets[0], favorite: true }],
    }),
  );
  expect(screen.getByRole("button", { name: "取消常用 山海" })).toBeTruthy();
});

test.each(["成功", "失败"])(
  "取消原号重试后核对本库当前设置，重读%s可恢复且不补写",
  async (result) => {
    const { base, old, load, save } = await failedFavorite();
    click("取消");
    const latest = { ...base, revision: "new", mode: "manual" as const };
    if (result === "成功") await act(async () => old.finish(latest));
    else {
      await act(async () => old.fail(new Error()));
      load.mockResolvedValueOnce(latest);
      click("重试读取阅读设置");
    }
    await screen.findByText("当前 · 手动");
    expect(save).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "重试提交" })).toBeNull();
  },
);

test("失败后外部刷新先返回新修订，旧核对不可回退或重开确认", async () => {
  const { base, old, load, view } = await failedFavorite();
  load.mockResolvedValueOnce({ ...base, revision: "new", mode: "manual" });
  view.refresh();
  await screen.findByText("当前 · 手动");
  await act(async () => old.finish({ ...base, revision: "old" }));
  expect(screen.getByText("当前 · 手动")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "重试提交" })).toBeNull();
});

test.each(["成功", "失败"])(
  "外部刷新先于提交发出，迟到%s不覆盖更晚的保存回执",
  async (result) => {
    const old = delayedSettings();
    const base = state();
    const load = vi
      .spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(base)
      .mockReturnValueOnce(old.waiting);
    vi.spyOn(commands, "readingTagsConfigure").mockResolvedValueOnce({
      ...base,
      revision: "saved",
      targets: [{ ...base.targets[0], favorite: true }],
    });
    const view = show();
    await screen.findByRole("button", { name: "设为常用 山海" });
    view.refresh();
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    click("设为常用 山海");
    click("确认设为常用");
    await screen.findByRole("button", { name: "取消常用 山海" });
    await act(async () => {
      if (result === "成功") old.finish(base);
      else old.fail(new Error());
      await old.waiting.catch(() => {});
    });
    expect(screen.getByRole("button", { name: "取消常用 山海" })).toBeTruthy();
    expect(load).toHaveBeenCalledTimes(2);
  },
);

test.each(["未完成", "读取失败"])(
  "提交中外部刷新%s，回执到达时重读最新修订而不回退",
  async (phase) => {
    const old = delayedSettings();
    const saving = delayedSettings();
    const base = state();
    const latest = { ...base, revision: "latest", mode: "manual" as const };
    const load = vi
      .spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(base)
      .mockReturnValueOnce(old.waiting)
      .mockResolvedValueOnce(latest);
    vi.spyOn(commands, "readingTagsConfigure").mockReturnValueOnce(
      saving.waiting,
    );
    const view = show();
    await screen.findByRole("button", { name: "设为常用 山海" });
    click("设为常用 山海");
    click("确认设为常用");
    view.refresh();
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    if (phase === "读取失败") {
      await act(async () => old.fail(new Error()));
      expect(
        screen.getByRole("button", { name: "确认设为常用" }),
      ).toHaveProperty("disabled", true);
    }
    await act(async () => saving.finish({ ...base, revision: "saved" }));
    if (phase === "未完成") await act(async () => old.finish(base));
    expect(load).toHaveBeenCalledTimes(3);
    await screen.findByText("当前 · 手动");
  },
);

test("首次读取失败只重试读取，不提交更改", async () => {
  const load = vi
    .spyOn(commands, "readingTagsManagement")
    .mockRejectedValueOnce(new Error())
    .mockResolvedValueOnce(state());
  const save = vi.spyOn(commands, "readingTagsConfigure");
  show();
  await screen.findByRole("button", { name: "重试读取阅读设置" });
  click("重试读取阅读设置");
  await screen.findByText("当前 · 学习");
  expect(load).toHaveBeenCalledTimes(2);
  expect(save).not.toHaveBeenCalled();
});

test.each(["成功", "失败"])(
  "重建资料库窗口后，旧提交迟到%s不刷新新库也不触发补读",
  async (result) => {
    const save = delayedSettings();
    vi.spyOn(commands, "readingTagsConfigure").mockReturnValueOnce(
      save.waiting,
    );
    const load = vi
      .spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(state())
      .mockResolvedValueOnce({ ...state(), revision: "new", mode: "manual" });
    const view = show(true);
    await screen.findByRole("button", { name: "解除屏蔽 山海" });
    click("解除屏蔽 山海");
    click("确认解除");
    view.unmount();
    show();
    await screen.findByText("当前 · 手动");
    await act(async () => {
      if (result === "成功")
        save.finish({ ...state(), revision: "old", blocks: [] });
      else save.fail(new Error());
      await save.waiting.catch(() => {});
    });
    expect(view.changed).not.toHaveBeenCalled();
    expect(load).toHaveBeenCalledTimes(2);
    expect(screen.getByText("当前 · 手动")).toBeTruthy();
  },
);

test("模拟双库窗口换代，旧读取晚到不会把屏蔽和授权带进已关闭元数据的新库", async () => {
  let finish!: (value: ReadingSettings) => void;
  const waiting = new Promise<ReadingSettings>((resolve) => {
    finish = resolve;
  });
  const load = vi
    .spyOn(commands, "readingTagsManagement")
    .mockReturnValueOnce(waiting)
    .mockResolvedValueOnce({
      ...state(),
      revision: "b1",
      targets: [],
      blocks: [],
      rules: null,
    });
  const a = show();
  await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
  a.unmount();
  show();
  await screen.findByText(/本地元数据已关闭/);
  await act(async () => {
    finish({ ...state(), authorized: ["content"] });
    await waiting;
  });
  expect(screen.queryByText(/山海/)).toBeNull();
  expect(screen.queryByLabelText("授权内容")).toBeNull();
});

test("作品内只改名称对照，沿用批次影响确认及本库修订，不提交阅读采纳", async () => {
  const changed = vi.fn();
  const invoke = vi.fn(async (name: string) => {
    if (name === "local_import_status") return { libraryUid: "sample" };
    if (name === "local_vocabulary")
      return { revision: 9, cancellableBatchIds: [17], rows: [] };
    if (name === "tags_list") return [];
    return null;
  });
  mockIPC(invoke);
  render(
    <ReadingMapping
      rawTag="sample:landscape"
      close={vi.fn()}
      changed={changed}
    />,
  );
  fireEvent.change(await screen.findByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "山海" },
  });
  click("保存次级 Tag");
  expect(screen.getByText(/同时取消 1 个未完成的批次/)).toBeTruthy();
  expect(invoke.mock.calls.some(([cmd]) => cmd === "local_mapping_save")).toBe(
    false,
  );
  click("确认保存次级 Tag");
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(1));
  expect(invoke).toHaveBeenCalledWith("local_mapping_save", {
    args: {
      revision: 9,
      cancelBatchIds: [17],
      libraryUid: "sample",
      changes: [
        {
          action: "map",
          name: "山海",
          namespace: "content",
          rawTag: "sample:landscape",
        },
      ],
    },
  });
  expect(invoke.mock.calls.some(([cmd]) => cmd === "reading_tags_submit")).toBe(
    false,
  );
});
test("刷新已收到更新的本库设置，旧保存响应不能重开自动授权", async () => {
  let finish!: (s: ReadingSettings) => void;
  const delayed = new Promise<ReadingSettings>((resolve) => {
    finish = resolve;
  });
  vi.spyOn(commands, "readingTagsConfigure").mockReturnValue(delayed);
  vi.spyOn(commands, "readingTagsManagement")
    .mockResolvedValueOnce(state())
    .mockResolvedValueOnce({ ...state(), revision: "a3", mode: "manual" });
  const view = show();
  fireEvent.click(await screen.findByLabelText("授权内容"));
  click("保存阅读设置");
  click("确认保存");
  view.rerender(
    <ReadingManagement
      changed={view.changed}
      openDictionary={view.openDictionary}
      openRules={view.openRules}
      revision={2}
    />,
  );
  await screen.findByText("当前 · 手动");
  await act(async () => {
    finish({ ...state(), revision: "a2", authorized: ["content"] });
    await delayed;
  });
  expect(screen.getByLabelText("手动")).toHaveProperty("checked", true);
  expect(screen.getByLabelText("授权内容")).toHaveProperty("checked", false);
});
test("脱敏原词不能写进对照，已屏蔽词不可在阅读入口重新指定", async () => {
  const invoke = vi.fn(async (name: string) => {
    if (name === "local_import_status") return { libraryUid: "sample" };
    if (name === "local_vocabulary")
      return {
        revision: 1,
        cancellableBatchIds: [],
        rows: [{ rawTag: "sample:blocked", status: "blocked" }],
      };
    return null;
  });
  mockIPC(invoke);
  const view = render(
    <ReadingMapping rawTag="[路径已隐藏]" close={vi.fn()} changed={vi.fn()} />,
  );
  expect(screen.getByText(/无法核对原词/)).toBeTruthy();
  expect(invoke).not.toHaveBeenCalled();
  view.rerender(
    <ReadingMapping
      rawTag="sample:blocked"
      close={vi.fn()}
      changed={vi.fn()}
    />,
  );
  await screen.findByText(/当前不能指定次级 Tag/);
  expect(screen.queryByLabelText("Tag 名称")).toBeNull();
  expect(invoke.mock.calls.some(([cmd]) => cmd === "local_mapping_save")).toBe(
    false,
  );
});

test.each(["先读回", "丢失回执", "另起草稿"] as const)(
  "保存授权后%s，只识别已提交的原草稿",
  async (phase) => {
    const current = state();
    const next: ReadingSettings = {
      ...current,
      revision: "a2",
      mode: "curated",
      authorized: ["content"],
    };
    const saved = delayedSettings();
    vi.spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(current)
      .mockResolvedValue(next);
    const write = vi
      .spyOn(commands, "readingTagsConfigure")
      .mockReturnValueOnce(saved.waiting);
    const view = show();
    fireEvent.click(await screen.findByLabelText("常用优先"));
    fireEvent.click(screen.getByLabelText("授权内容"));
    click("保存阅读设置");
    click("确认保存");
    view.refresh();
    await screen.findByText("当前 · 常用优先");
    expect(screen.queryByText(/未套用旧草稿/)).toBeNull();
    if (phase === "另起草稿") fireEvent.click(screen.getByLabelText("手动"));
    await act(async () => {
      if (phase === "丢失回执") saved.fail(Error("回执丢失"));
      else saved.finish(next);
    });
    expect(screen.queryByText(/未套用旧草稿/)).toBeNull();
    expect(
      screen.getByLabelText(phase === "另起草稿" ? "手动" : "常用优先"),
    ).toHaveProperty("checked", true);
    expect(screen.getByLabelText("授权内容")).toHaveProperty(
      "checked",
      phase !== "另起草稿",
    );
    expect(screen.getByRole("button", { name: "保存阅读设置" })).toHaveProperty(
      "disabled",
      phase !== "另起草稿",
    );
    expect(write).toHaveBeenCalledOnce();
  },
);

test.each(["改类", "合并", "删除", "重试"] as const)(
  "相同查找词下收到新修订，%s 后只可按新身份确认常用",
  async (change) => {
    const old = {
      id: 8,
      name: "晴空",
      namespace: "content",
      workCount: 1,
    } as const;
    const current = {
      ...old,
      id: change === "合并" ? 9 : 8,
      namespace: "author" as const,
    };
    const late = delayedSettings<(typeof old)[]>();
    const fresh = delayedSettings<(typeof current)[]>();
    const load = vi
      .spyOn(commands, "tagsList")
      .mockReturnValueOnce(
        change === "合并" ? late.waiting : Promise.resolve([old]),
      )
      .mockReturnValueOnce(fresh.waiting)
      .mockResolvedValue([{ ...old, id: 10 }, current]);
    vi.spyOn(commands, "readingTagsManagement")
      .mockResolvedValueOnce(state())
      .mockResolvedValue({ ...state(), revision: "new" });
    const save = vi
      .spyOn(commands, "readingTagsConfigure")
      .mockResolvedValue({ ...state(), revision: "done" });
    const view = show();
    fireEvent.change(await screen.findByLabelText("查找本库标签"), {
      target: { value: "晴空" },
    });
    if (change === "合并")
      await waitFor(() => expect(load).toHaveBeenCalledOnce());
    else {
      await screen.findByText("内容 · 晴空");
      if (change === "改类") click("设为常用 晴空");
    }
    view.refresh();
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    await act(async () => late.finish([old]));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("button", { name: "设为常用 晴空" })).toBeNull();
    if (change === "重试") {
      await act(async () => fresh.fail(Error("断开")));
      expect(screen.queryByText("未找到匹配标签。")).toBeNull();
      click("重试查找本库标签");
    } else
      await act(async () => fresh.finish(change === "删除" ? [] : [current]));
    expect(screen.getByLabelText("查找本库标签")).toHaveProperty(
      "value",
      "晴空",
    );
    expect(save).not.toHaveBeenCalled();
    if (change === "删除") {
      expect(screen.getByText("未找到匹配标签。")).toBeTruthy();
      return;
    }
    const author = await screen.findByText("作者 · 晴空");
    if (change === "重试") expect(screen.getByText("内容 · 晴空")).toBeTruthy();
    const target = within(author.closest("li")!).getByRole("button", {
      name: "设为常用 晴空",
    });
    expect(target.getAttribute("aria-description")).toBe("作者");
    fireEvent.click(target);
    expect(screen.getByRole("dialog").textContent).toContain("作者 · 晴空");
    click("确认设为常用");
    await waitFor(() =>
      expect(save).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          revision: "new",
          command: { kind: "favorite", tag: current.id, value: true },
        }),
      ),
    );
  },
);
