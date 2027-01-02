import { sampleLibrary } from "../../mocks/desktop";
import * as windowState from "../../ipc/desktop";
import { finishWrites, trackWrite } from "../../state/pendingWrites";
import {
  departing,
  preparePreview,
  switchWithDeparture,
  withDeparture,
} from "../../state/departure";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { displayDate } from "../../components/displays";
import {
  commands,
  EVENTS,
  type WorkDetail,
  type OpenEditionResult,
} from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
import { previewTransfer } from "../libraries/transfer/transaction";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  clearMocks();
  localStorage.clear();
});

async function summary(
  save?: () => Promise<void>,
  versions = 3,
  extraTags: WorkDetail["tags"] = [],
) {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(
    function (this: HTMLElement) {
      return this.classList.contains("summary-grid") ? 462 : 840;
    },
  );
  const mock = createLibraryMock(30);
  const invoke = vi.fn(
    async (name: string, payload: Parameters<typeof mock>[1]) => {
      if (name === "progress_set" && save) return save();
      if (name === "edition_trash" && versions > 1) {
        versions -= 1;
        return null;
      }
      const result = await mock(name, payload);
      if (name === "work_get") {
        const detail = result as WorkDetail;
        return {
          ...detail,
          tags: [...detail.tags, ...extraTags],
          editions: Array.from({ length: versions }, (_, i) => ({
            ...detail.editions[0],
            id: i + 1,
            relPath: "合成版本" + (i + 1),
          })),
        };
      }
      if (name === "edition_preview") {
        const preview = result as OpenEditionResult;
        const id = (payload as { args: { editionId: number } }).args.editionId;
        return {
          ...preview,
          pageCount: id === 3 ? 20 : versions === 2 ? 26 : 25,
        };
      }
      return result;
    },
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  await drawer.findByRole("button", { name: "打开第 6 页" });
  return {
    drawer,
    invoke,
    refresh: async (count: number) => {
      versions = count;
      await act(() =>
        emitMockEvent(EVENTS.libraryChanged, {
          added: [],
          updated: [1],
          removed: [],
          reset: false,
        }),
      );
    },
  };
}
test("摘要和详情的作者与社团加粗，原作和语言按正文显示，字段名不折行", async () => {
  const { styles } = await vi.importActual<{ styles: string }>(
    "../../styles/loadCss.mjs",
  );
  render(<style>{styles}</style>);
  const { drawer } = await summary(
    undefined,
    1,
    (["circle", "ip", "language"] as const).map((namespace, index) => ({
      tag: { namespace, name: namespace, id: 101 + index, workCount: 1 },
      source: "manual",
      confidence: 1,
      confirmed: true,
    })),
  );
  function check(container: typeof drawer) {
    const metadata = container.getByText("加入时间").closest("dl")!;
    for (const label of metadata.querySelectorAll("dt")) {
      expect(getComputedStyle(label).whiteSpace).toBe("nowrap");
    }
    for (const name of ["示例作者", "circle", "ip", "language"]) {
      const value = within(metadata).getByText(name);
      const style = getComputedStyle(value);
      expect(style.borderTopWidth).toBe("0px");
      expect(style.whiteSpace).toBe("normal");
      expect(style.fontWeight === "700").toBe(
        name === "示例作者" || name === "circle",
      );
    }
  }
  check(drawer);
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const page = within(await screen.findByRole("region", { name: "作品详情" }));
  await page.findByText("加入时间");
  check(page);
});

test("摘要只显示信息、可筛选的只读标签、前三行和阅读与详情入口", async () => {
  const { drawer, invoke, refresh } = await summary();
  expect(drawer.getAllByRole("button", { name: /^打开第/ })).toHaveLength(15);
  fireEvent.click(drawer.getByRole("button", { name: "显示全部（共 25 页）" }));
  expect(drawer.getAllByRole("button", { name: /^打开第/ })).toHaveLength(25);
  expect(drawer.getByText("Tag")).toBeTruthy();
  expect(drawer.queryByRole("combobox")).toBeNull();
  expect(drawer.queryByRole("button", { name: /删除 Tag/ })).toBeNull();
  expect(
    drawer.queryByRole("heading", { name: /版本|翻看|建议|文件夹|Tag/ }),
  ).toBeNull();
  const bar = drawer
    .getByRole("heading", { name: "作品摘要" })
    .closest(".drawer-bar");
  expect(bar?.contains(drawer.getByRole("button", { name: "阅读" }))).toBe(
    true,
  );
  expect(
    bar?.contains(drawer.getByRole("button", { name: "进入详情页" })),
  ).toBe(true);
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("edition_open");
  await refresh(2);
  expect(
    await drawer.findByRole("button", { name: "打开第 26 页" }),
  ).toBeTruthy();
  expect(drawer.getByText("版本").nextElementSibling?.textContent).toBe("2");
  fireEvent.click(drawer.getByRole("button", { name: "筛选 Tag 示例作者" }));
  expect(
    await screen.findByRole("button", { name: "移除条件 包含 作者：示例作者" }),
  ).toBeTruthy();
});
test("详情更多再点、外点、侧键及版本变化只收起当前菜单，不跳转或误删", async () => {
  const { drawer, invoke, refresh } = await summary();
  await commands.workSetNotes({ workId: 1, notes: "需保留" });
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const region = await screen.findByRole("region", { name: "作品详情" });
  const page = within(region);
  const edition = await page.findByRole("combobox", { name: "翻看版本" });
  fireEvent.change(edition, { target: { value: "3" } });
  const more = page.getByRole("button", { name: "更多" });
  const press = (target: HTMLElement) => {
    fireEvent.pointerDown(target);
    fireEvent.pointerUp(target);
    fireEvent.click(target);
  };
  const menu = () => screen.queryByRole("menu", { name: "作品操作" });
  fireEvent.change(page.getByLabelText("Tag 名称"), {
    target: { value: "意外添加" },
  });
  for (const target of [
    more,
    ...["返回", "删除 Tag 示例作者", "清空", "新建 Tag"].map((name) =>
      page.getByRole("button", { name }),
    ),
  ]) {
    press(more);
    expect(menu()).toBeTruthy();
    press(target);
    expect(menu()).toBeNull();
    expect(more.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(more);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(region.isConnected).toBe(true);
  }
  press(more);
  fireEvent.mouseDown(window, { button: 4 });
  expect(menu()).toBeTruthy();
  fireEvent.mouseDown(window, { button: 3 });
  expect(menu()).toBeNull();
  expect(region.isConnected).toBe(true);
  press(more);
  const stale = screen.getByRole("menuitem", { name: "移到回收站" });
  await refresh(1);
  await waitFor(() => expect(menu()).toBeNull());
  fireEvent.click(stale);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(
    invoke.mock.calls.filter(([name]) =>
      [
        "edition_trash",
        "edition_reveal",
        "work_remove_tag",
        "work_add_tag",
        "work_add_existing_tag",
      ].includes(name),
    ),
  ).toEqual([]);
  expect(
    invoke.mock.calls.filter(([name]) => name === "work_set_notes"),
  ).toHaveLength(1);
  expect(page.getByDisplayValue("需保留")).toBeTruthy();
});

test.each([1, 3])("详情更多菜单移走所选版本（共 %i 版）", async (versions) => {
  const { drawer, invoke } = await summary(undefined, versions);
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const region = await screen.findByRole("region", { name: "作品详情" });
  const page = within(region);
  await page.findByRole("button", { name: "打开第 1 页" });
  if (versions > 1)
    fireEvent.change(page.getByRole("combobox", { name: "翻看版本" }), {
      target: { value: "3" },
    });
  fireEvent.click(page.getByRole("button", { name: "更多" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "移到回收站" }));
  const dialog = within(screen.getByRole("dialog", { name: "移到回收站" }));
  expect(dialog.getByText(new RegExp("合成版本" + versions))).toBeTruthy();
  fireEvent.click(dialog.getByRole("button", { name: "移到回收站" }));
  await screen.findByText("已移到回收站");
  expect(invoke).toHaveBeenCalledWith("edition_trash", {
    args: { editionId: versions },
  });
  if (versions === 1) expect(region.isConnected).toBe(false);
  else {
    const select = page.getByRole("combobox", {
      name: "翻看版本",
    }) as HTMLSelectElement;
    await waitFor(() => expect(select.options).toHaveLength(2));
    expect(select.value).toBe("1");
  }
});

test("详情翻看默认三行，展开和切换版本，变化通知移除版本，返回与侧键共用历史", async () => {
  const { drawer, invoke, refresh } = await summary();
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const page = within(await screen.findByRole("region", { name: "作品详情" }));
  const more = () =>
    page.findByRole("button", { name: "显示全部（共 25 页）" });
  const pages = () => page.getAllByRole("button", { name: /^打开第/ });
  const button = await more();
  expect(pages()).toHaveLength(21);
  expect(document.querySelector(".preview-fade")).toBeTruthy();
  fireEvent.click(button);
  expect(pages()).toHaveLength(25);
  expect(document.querySelector(".preview-fade")).toBeNull();
  await refresh(2);
  await page.findByRole("button", { name: "打开第 26 页" });
  await refresh(3);
  await waitFor(() => expect(pages()).toHaveLength(25));
  const select = page.getByRole("combobox", { name: "翻看版本" });
  fireEvent.change(select, { target: { value: "2" } });
  await more();
  expect(pages()).toHaveLength(21);
  fireEvent.change(select, { target: { value: "3" } });
  await page.findByRole("button", { name: "打开第 20 页" });
  const menu = page.getByRole("button", { name: "更多" });
  expect(menu.title).toBe("更多");
  expect(menu.querySelector("svg")?.dataset.icon).toBe("moreVertical");
  expect(page.getByRole("button", { name: "返回" }).title).toBe("返回");
  expect(
    page.getByRole("button", { name: "返回" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("previous");
  fireEvent.click(menu);
  const reveal = screen.getByRole("menuitem", { name: "在资源管理器中显示" });
  fireEvent.keyDown(reveal, { key: "Escape" });
  expect(reveal.isConnected).toBe(false);
  fireEvent.click(menu);
  fireEvent.pointerDown(page.getByRole("heading", { name: "作品详情" }));
  expect(screen.queryByRole("menuitem")).toBeNull();
  fireEvent.click(menu);
  fireEvent.keyDown(
    screen.getByRole("menuitem", { name: "在资源管理器中显示" }),
    { key: "Enter" },
  );
  expect(invoke).toHaveBeenCalledWith("edition_reveal", {
    args: { editionId: 3 },
  });
  expect(document.querySelector(".preview-fade")).toBeNull();
  expect(page.queryByRole("button", { name: /显示全部/ })).toBeNull();
  await refresh(1);
  await more();
  expect(select.isConnected).toBe(false);
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("edition_open");
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain("progress_set");
  fireEvent.click(page.getByRole("button", { name: "删除 Tag 示例作者" }));
  const confirm = screen.getByRole("dialog", { name: /删除 Tag/ });
  fireEvent.mouseDown(window, { button: 3 });
  expect(confirm.isConnected).toBe(false);
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.mouseDown(window, { button: 4 });
  await screen.findByRole("region", { name: "作品详情" });
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByRole("listbox", { name: "封面墙" });
});
test("摘要从指定页阅读，阅读器摘要等待进度保存后关闭并进入详情页", async () => {
  let finish!: () => void;
  const { drawer, invoke } = await summary(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  fireEvent.click(drawer.getByRole("button", { name: "打开第 4 页" }));
  const viewer = await screen.findByRole("dialog", { name: "查看器" });
  expect(await within(viewer).findByRole("slider")).toHaveProperty(
    "value",
    "4",
  );
  fireEvent.click(within(viewer).getByRole("button", { name: "详情" }));
  const panel = within(await screen.findByRole("dialog", { name: "作品摘要" }));
  fireEvent.click(await panel.findByRole("button", { name: "进入详情页" }));
  expect(invoke).toHaveBeenCalledWith("progress_set", {
    args: { editionId: 1, page: 3 },
  });
  expect(viewer.isConnected).toBe(true);
  expect(screen.queryByRole("region", { name: "作品详情" })).toBeNull();
  await act(async () => finish());
  await screen.findByRole("region", { name: "作品详情" });
  expect(viewer.isConnected).toBe(false);
});
test("进入详情页时保存失败保留阅读器，重试成功后再跳转", async () => {
  const save = vi
    .fn<() => Promise<void>>()
    .mockRejectedValueOnce(new Error("进度写入失败"))
    .mockResolvedValue(undefined);
  const { drawer } = await summary(save);
  fireEvent.click(drawer.getByRole("button", { name: "阅读" }));
  const viewer = await screen.findByRole("dialog", { name: "查看器" });
  fireEvent.click(await within(viewer).findByRole("button", { name: "详情" }));
  const enter = await screen.findByRole("button", { name: "进入详情页" });
  await act(async () => fireEvent.click(enter));
  expect(save).toHaveBeenCalledTimes(1);
  expect(viewer.isConnected).toBe(true);
  expect(screen.queryByRole("region", { name: "作品详情" })).toBeNull();
  fireEvent.click(enter);
  await screen.findByRole("region", { name: "作品详情" });
  expect(save).toHaveBeenCalledTimes(2);
  expect(viewer.isConnected).toBe(false);
});

test.each([
  ["接受", "suggestions_accept"],
  ["忽略", "suggestions_reject"],
])("摘要%s建议后刷新 Tag 和建议，空列表隐藏", async (label, command) => {
  const { drawer, invoke } = await summary();
  const list = drawer.getByRole("list", { name: "建议 Tag" });
  invoke.mockClear();
  fireEvent.click(
    within(list).getByRole("button", { name: label + "建议 测试署名" }),
  );
  await waitFor(() =>
    expect(drawer.queryByRole("list", { name: "建议 Tag" })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith(command, { args: { ids: [1] } });
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain(
    "suggestions_for_work",
  );
  for (const name of ["work_get", "reading_tags_get"])
    expect(invoke).toHaveBeenCalledWith(name, { args: { workId: 1 } });
  if (label === "接受")
    expect(
      await drawer.findByRole("button", { name: "筛选 Tag 测试署名" }),
    ).toBeTruthy();
});

test("详情页预加载设置默认三秒，可关闭或自定义三十秒，重新打开保留", async () => {
  mockIPC(createLibraryMock(30), { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  const settings = () =>
    fireEvent.click(screen.getByRole("button", { name: "设置" }));
  const select = () =>
    screen.findByRole<HTMLSelectElement>("combobox", {
      name: "详情页预加载缩略图",
    });
  settings();
  const field = await select();
  expect(field.value).toBe("3");
  expect(field.options).toHaveLength(5);
  fireEvent.change(field, { target: { value: "0" } });
  expect(localStorage.getItem("benzi.ui.detail.preloadSeconds")).toBe("0");
  fireEvent.change(field, { target: { value: "custom" } });
  fireEvent.change(screen.getByLabelText("自定义预加载秒数"), {
    target: { value: "30" },
  });
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  settings();
  expect((await select()).value).toBe("custom");
  expect(
    screen.getByLabelText<HTMLInputElement>("自定义预加载秒数").value,
  ).toBe("30");
});

async function openNotes(initial?: string) {
  const { drawer, invoke, refresh } = await summary();
  if (initial) {
    await act(async () => {
      await commands.workSetNotes({ workId: 1, notes: initial });
    });
  }
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const input =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  const page = within(screen.getByRole("region", { name: "作品详情" }));
  return {
    input,
    page,
    refresh,
    writes: () =>
      invoke.mock.calls.filter(([name]) => name === "work_set_notes"),
  };
}

test.each(["取消", "放弃", "保存"])(
  "切库入口移焦后可明确选择%s笔记",
  async (decision) => {
    const { input, writes } = await openNotes();
    fireEvent.change(input, { target: { value: "尚未保存" } });
    const menu = screen.getByRole("button", { name: "切换资料库" });
    if (decision === "放弃") {
      fireEvent.keyDown(input, { key: "Tab" });
      fireEvent.blur(input, {
        relatedTarget: screen.getByRole("button", { name: "保存" }),
      });
    } else fireEvent.blur(input, { relatedTarget: menu });
    const run = vi.fn(async () => {});
    const leave = withDeparture(run);
    const dialog = within(
      await screen.findByRole("dialog", { name: "保存作品笔记？" }),
    );
    expect(writes()).toHaveLength(0);
    await expect(withDeparture(run)).rejects.toThrow("正在处理");
    await act(async () => {
      fireEvent.click(dialog.getByRole("button", { name: decision }));
      expect(await leave).toBe(decision !== "取消");
    });
    expect(run).toHaveBeenCalledTimes(decision === "取消" ? 0 : 1);
    expect(writes()).toHaveLength(decision === "保存" ? 1 : 0);
    expect(input.value).toBe(decision === "放弃" ? "" : "尚未保存");
  },
);

async function holdFirstNote(initial = "原文") {
  const notes = await openNotes(initial);
  const { input } = notes;
  let release!: () => void;
  let reject!: (error: Error) => void;
  const pending = new Promise<void>((resolve, fail) => {
    release = resolve;
    reject = fail;
  });
  const original = commands.workSetNotes;
  const write = vi
    .spyOn(commands, "workSetNotes")
    .mockImplementationOnce(async (args) => {
      await pending;
      return original(args);
    });
  fireEvent.change(input, { target: { value: "第一稿" } });
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  expect(write).toHaveBeenCalledWith({ workId: 1, notes: "第一稿" });
  expect(input.readOnly).toBe(false);
  return { ...notes, write, release, reject };
}

async function leaveWriting(mode: "保存" | "失焦" | "清空" = "保存") {
  const { input, page } = await openNotes("原文");
  let reject!: (error: unknown) => void;
  const task = new Promise<never>((_, fail) => {
    reject = fail;
  });
  const write = vi.spyOn(commands, "workSetNotes").mockReturnValueOnce(task);
  if (mode !== "清空")
    fireEvent.change(input, { target: { value: "未能保存的第二稿" } });
  if (mode === "失焦") fireEvent.blur(input);
  else fireEvent.click(page.getByRole("button", { name: mode }));
  expect(write).toHaveBeenCalledTimes(1);
  if (mode === "失焦") fireEvent.mouseDown(window, { button: 3 });
  else fireEvent.click(page.getByRole("button", { name: "返回" }));
  expect(input.isConnected).toBe(false);
  expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
  async function fail() {
    await act(async () => {
      const settled = finishWrites();
      reject({
        code: "busy",
        message: "合成保存失败",
        retryable: true,
        detail: null,
      });
      await expect(settled).rejects.toMatchObject({ code: "busy" });
    });
    await screen.findByText("合成保存失败");
  }
  return { write, fail, reject };
}

async function reopenNotes(id = 1) {
  fireEvent.click(await screen.findByText("サンプル作品 0000" + id));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  fireEvent.click(await drawer.findByRole("button", { name: "进入详情页" }));
  const input =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  const page = within(screen.getByRole("region", { name: "作品详情" }));
  return { input, page };
}

test.each(["保存", "失焦", "清空"] as const)(
  "%s在途返回，旧页失败后重开同作保留失败草稿并能重试",
  async (mode) => {
    const { write, fail } = await leaveWriting(mode);
    await fail();
    const { input, page } = await reopenNotes();
    const draft = mode === "清空" ? "" : "未能保存的第二稿";
    expect(input.value).toBe(draft);
    const save = page.getByRole("button", { name: "保存" });
    expect(save).toHaveProperty("disabled", false);
    expect(write).toHaveBeenCalledTimes(1);
    fireEvent.click(save);
    await act(async () => finishWrites());
    expect(write).toHaveBeenCalledTimes(2);
    expect((await commands.workGet({ workId: 1 })).notes).toBe(draft || null);
  },
);

test("旧保存失败晚于重开同作，未修改时恢复失败稿", async () => {
  const { fail } = await leaveWriting();
  const { input } = await reopenNotes();
  expect(input.value).toBe("原文");
  await fail();
  expect(input.value).toBe("未能保存的第二稿");
});

test.each(["新输入", "原文", "已排队"])(
  "旧回执失败不覆盖重开的%s",
  async (kind) => {
    const { fail, write } = await leaveWriting();
    const { input, page } = await reopenNotes();
    fireEvent.change(input, { target: { value: "新输入" } });
    if (kind === "原文") fireEvent.change(input, { target: { value: "原文" } });
    if (kind === "已排队") {
      fireEvent.blur(input);
      fireEvent.click(page.getByRole("button", { name: "返回" }));
    }
    await fail();
    if (kind === "已排队") {
      await act(async () => finishWrites());
      expect(write.mock.calls.map(([args]) => args.notes)).toEqual([
        "未能保存的第二稿",
        "新输入",
      ]);
      expect((await reopenNotes()).input.value).toBe("新输入");
    } else {
      expect(input.value).toBe(kind);
      expect(write).toHaveBeenCalledTimes(1);
    }
    expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
  },
);

const recoverButton = () => screen.getByRole("button", { name: "处理草稿" });
async function recoverDialog() {
  const prompt = within(
    await screen.findByRole("dialog", { name: "保存作品笔记？" }),
  );
  expect(prompt.getByRole("button", { name: "取消" })).toHaveProperty(
    "autofocus",
    true,
  );
  return prompt;
}

test("离页失败不改其他作品，保留队尾最新文，取消后再次打开可编辑", async () => {
  const { input, page, reject, write } = await holdFirstNote();
  fireEvent.change(input, { target: { value: "最后一稿" } });
  fireEvent.blur(input);
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  const other = await reopenNotes(2);
  fireEvent.change(other.input, { target: { value: "另一部作品的新文" } });
  await act(async () => {
    const settled = finishWrites();
    reject(new Error("保存失败"));
    await expect(settled).rejects.toThrow("保存失败");
  });
  expect(other.input.value).toBe("另一部作品的新文");
  expect(document.body.textContent).not.toContain("最后一稿");
  fireEvent.click(recoverButton());
  const prompt = await recoverDialog();
  expect(prompt.queryByRole("textbox")).toBeNull();
  fireEvent.click(prompt.getByRole("button", { name: "查看并编辑草稿" }));
  const recovered = prompt.getByRole<HTMLTextAreaElement>("textbox");
  expect(recovered.value).toBe("最后一稿");
  fireEvent.change(recovered, { target: { value: "继续修订" } });
  fireEvent.click(prompt.getByRole("button", { name: "取消" }));
  expect(write).toHaveBeenCalledTimes(1);
  fireEvent.click(recoverButton());
  fireEvent.click(
    (await recoverDialog()).getByRole("button", { name: "保存" }),
  );
  await act(async () => finishWrites());
  expect(write).toHaveBeenLastCalledWith({ workId: 1, notes: "继续修订" });
  expect(other.input.value).toBe("另一部作品的新文");
  expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
  expect(JSON.stringify(localStorage)).not.toContain("继续修订");
});

test("失败草稿阻止过期重启，取消拆分不取预览，明确放弃才继续", async () => {
  const { fail, write } = await leaveWriting();
  await fail();
  const restart = vi.fn(async () => {});
  await expect(
    withDeparture(restart, { requirePreview: true }),
  ).rejects.toThrow("重新预览");
  expect(restart).not.toHaveBeenCalled();
  const preview = vi.spyOn(commands, "partitionPreview");
  const plan = previewTransfer({
    mode: "split",
    roots: ["1"],
    name: "拆出库",
    path: null,
  });
  await answerNote("取消");
  expect(await plan).toBeUndefined();
  expect(preview).not.toHaveBeenCalled();
  expect(recoverButton()).toBeTruthy();
  const next = preparePreview();
  await answerNote("放弃");
  expect(await next).toBe(true);
  expect((await reopenNotes()).input.value).toBe("原文");
  expect(write).toHaveBeenCalledTimes(1);
});

test("故障作品已不可访问，切库前重试失败可以取消或放弃", async () => {
  const { fail, write } = await leaveWriting();
  await fail();
  const prepare = vi
    .spyOn(commands, "libraryPrepare")
    .mockRejectedValue(new Error("模拟停止"));
  write.mockRejectedValueOnce({
    code: "not_found",
    message: "找不到原作品",
    detail: null,
    retryable: false,
  });
  const leave = switchWithDeparture("b".repeat(32));
  const prompt = await recoverDialog();
  fireEvent.click(prompt.getByRole("button", { name: "保存" }));
  await screen.findByText("找不到原作品");
  expect(prepare).not.toHaveBeenCalled();
  await answerNote("取消");
  expect(await leave).toBe(false);
  expect(recoverButton()).toBeTruthy();
  const retry = expect(switchWithDeparture("b".repeat(32))).rejects.toThrow(
    "模拟停止",
  );
  await answerNote("放弃");
  await retry;
  expect(prepare).toHaveBeenCalledOnce();
  expect(write).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
});

test.each(["退出", "切库", "拆分预览"])(
  "%s的笔记确认排在摘要之前，侧键只取消顶层，保留下层原词输入",
  async (mode) => {
    localStorage.setItem("benzi.ui.closeAction", "exit");
    const { fail, write } = await leaveWriting();
    await fail();
    const close = vi.spyOn(commands, "appWindowClose");
    const prepare = vi.spyOn(commands, "libraryPrepare");
    const mapping = vi.spyOn(commands, "localMappingSave");
    const local = await commands.localImportStatus();
    await commands.localImportSave({
      libraryUid: local.libraryUid,
      enabled: true,
      onScan: false,
      confirmAuto: false,
      rules: { ...local.rules, content: "pending" },
    });
    fireEvent.click(await screen.findByText("サンプル作品 00001"));
    const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
    fireEvent.click(
      await within(drawer).findByRole("button", { name: "作品自带标签（4）" }),
    );
    fireEvent.click(
      within(drawer).getByRole("button", { name: "更多操作 · 旅行" }),
    );
    fireEvent.click(screen.getByRole("menuitem", { name: "识别为…" }));
    fireEvent.change(await screen.findByLabelText("请选择分类"), {
      target: { value: "content" },
    });
    const field = screen.getByLabelText<HTMLInputElement>("Tag 名称");
    fireEvent.change(field, { target: { value: "合成未提交对照" } });
    field.focus();
    const leave =
      mode === "切库"
        ? switchWithDeparture("b".repeat(32))
        : mode === "拆分预览"
          ? preparePreview()
          : undefined;
    if (mode === "退出") await closeWindow();
    const prompt = await recoverDialog();
    const cancel = prompt.getByRole("button", { name: "取消" });
    cancel.focus();
    // 切库和预览的询问早于 pauseInput。焦点临时移走时也不能误关旧框。
    if (mode !== "退出") cancel.blur();
    expect(Boolean(drawer.inert)).toBe(mode === "退出");
    fireEvent.mouseDown(window, { button: 4 });
    expect(cancel.isConnected).toBe(true);
    expect(field.isConnected).toBe(true);
    fireEvent.mouseDown(window, { button: 3 });
    expect(field.isConnected).toBe(true);
    expect(cancel.isConnected).toBe(false);
    await waitFor(() => expect(departing()).toBe(false));
    if (leave) {
      expect(await leave).toBe(false);
      expect(close).not.toHaveBeenCalled();
    } else {
      expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
    }
    expect(prepare).not.toHaveBeenCalled();
    expect(Boolean(drawer.inert)).toBe(false);
    expect(field.value).toBe("合成未提交对照");
    fireEvent.change(field, { target: { value: "仍可继续编辑" } });
    expect(field.value).toBe("仍可继续编辑");
    fireEvent.mouseDown(window, { button: 3 });
    expect(field.isConnected).toBe(false);
    expect(drawer.isConnected).toBe(true);
    fireEvent.mouseDown(window, { button: 3 });
    expect(drawer.isConnected).toBe(false);
    expect(mapping).not.toHaveBeenCalled();
    expect(write).toHaveBeenCalledTimes(1);
    fireEvent.click(recoverButton());
    fireEvent.click(
      (await recoverDialog()).getByRole("button", { name: "查看并编辑草稿" }),
    );
    expect(screen.getByLabelText("待恢复的作品笔记")).toHaveProperty(
      "value",
      "未能保存的第二稿",
    );
    fireEvent.mouseDown(window, { button: 3 });
    expect(screen.queryByLabelText("待恢复的作品笔记")).toBeNull();
    expect(recoverButton()).toBeTruthy();
  },
);

test("退出等待与笔记重试忙时，侧键连按不能关闭摘要或跳过确认", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { fail, write } = await leaveWriting();
  await fail();
  const close = vi.spyOn(commands, "appWindowClose");
  fireEvent.click(await screen.findByText("サンプル作品 00002"));
  const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
  let finish!: () => void;
  trackWrite(
    new Promise<void>((resolve) => {
      finish = resolve;
    }),
  );
  await closeWindow();
  expect(drawer.inert).toBe(true);
  fireEvent.mouseDown(window, { button: 3 });
  await act(async () => finish());
  const prompt = await recoverDialog();
  expect(drawer.isConnected).toBe(true);
  let reject!: (error: Error) => void;
  write.mockReturnValueOnce(
    new Promise<never>((_, fail) => {
      reject = fail;
    }),
  );
  fireEvent.click(prompt.getByRole("button", { name: "保存" }));
  const cancel = prompt.getByRole("button", { name: "取消" });
  expect(cancel).toHaveProperty("disabled", true);
  for (const button of [3, 4, 3]) fireEvent.mouseDown(window, { button });
  await act(async () => reject(new Error("模拟重试失败")));
  expect(close).not.toHaveBeenCalled();
  expect(drawer.isConnected).toBe(true);
  expect(cancel.isConnected).toBe(true);
  expect(cancel).toHaveProperty("disabled", false);
  fireEvent.mouseDown(window, { button: 3 });
  await waitFor(() =>
    expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" }),
  );
  expect(drawer.isConnected).toBe(true);
  expect(drawer.inert).toBe(false);
  expect(write).toHaveBeenCalledTimes(2);
  expect(recoverButton()).toBeTruthy();
});

test("笔记确认覆盖跨端授权时，侧键按下不触发底层快捷面板外点关闭", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { fail, write } = await leaveWriting();
  await fail();
  const close = vi.spyOn(commands, "appWindowClose");
  const save = vi.spyOn(commands, "remotePermissionsSet");
  fireEvent.click(screen.getByTitle("跨端访问"));
  const quick = await screen.findByRole("dialog", { name: "跨端访问" });
  fireEvent.click(
    await within(quick).findByRole("button", { name: "设置默认授权" }),
  );
  const box = await screen.findByLabelText<HTMLInputElement>("示例资料库");
  fireEvent.click(box);
  await closeWindow();
  const cancel = (await recoverDialog()).getByRole("button", { name: "取消" });
  for (const button of [4, 3]) {
    // 原生 pointerdown 若被 preventDefault，后续 mousedown 可能不会送到。
    expect(
      fireEvent.pointerDown(cancel, { button, pointerType: "mouse" }),
    ).toBe(true);
    expect(box.isConnected).toBe(true);
    expect(cancel.isConnected).toBe(true);
    fireEvent.mouseDown(cancel, { button });
  }
  await waitFor(() =>
    expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" }),
  );
  expect(box.isConnected).toBe(true);
  expect(box.checked).toBe(true);
  fireEvent.mouseDown(box, { button: 3 });
  expect(box.isConnected).toBe(false);
  expect(quick.isConnected).toBe(true);
  fireEvent.pointerDown(document.body, { button: 0 });
  expect(quick.isConnected).toBe(false);
  expect(save).not.toHaveBeenCalled();
  expect(write).toHaveBeenCalledTimes(1);
});

test("退出遇到离页失败稿时允许取消，编辑后保存成功才退出", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { fail, write } = await leaveWriting("清空");
  const close = vi.spyOn(commands, "appWindowClose");
  await fail();
  await closeWindow();
  expect((await recoverDialog()).getByText(/保存将清空/)).toBeTruthy();
  expect(close).not.toHaveBeenCalled();
  await answerNote("取消");
  expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
  expect(document.body.inert).toBe(false);
  await closeWindow();
  const prompt = await recoverDialog();
  fireEvent.click(prompt.getByRole("button", { name: "查看并编辑草稿" }));
  const input = prompt.getByRole<HTMLTextAreaElement>("textbox");
  expect(input.value).toBe("");
  fireEvent.change(input, { target: { value: "退出前修订" } });
  await answerNote("保存");
  expect(write).toHaveBeenLastCalledWith({ workId: 1, notes: "退出前修订" });
  expect(close).toHaveBeenLastCalledWith({ action: "exit" });
});

test("退出等待已离页的写入失败后取消，放弃草稿再退出不补写", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { fail, write } = await leaveWriting();
  const close = vi.spyOn(commands, "appWindowClose");
  await closeWindow();
  expect(close).not.toHaveBeenCalled();
  await fail();
  await waitFor(() =>
    expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" }),
  );
  expect(document.body.inert).toBe(false);
  await closeWindow();
  await answerNote("放弃");
  expect(close).toHaveBeenLastCalledWith({ action: "exit" });
  expect(write).toHaveBeenCalledTimes(1);
});

test("重开失败稿后放弃需确认，取消保留，确认后不再补写", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const close = vi.spyOn(commands, "appWindowClose");
  const { fail, write } = await leaveWriting();
  await fail();
  const { input, page } = await reopenNotes();
  for (const action of ["取消", "放弃"]) {
    fireEvent.click(page.getByRole("button", { name: "放弃草稿" }));
    const confirm = within(
      await screen.findByRole("dialog", { name: "放弃未保存的笔记？" }),
    );
    // showModal 会主动移走文本框焦点，确认前不能因失焦或关窗替用户保存。
    fireEvent.blur(input, {
      relatedTarget: confirm.getByRole("button", { name: "取消" }),
    });
    expect(write).toHaveBeenCalledTimes(1);
    if (action === "取消") {
      await closeWindow();
      expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
      expect(write).toHaveBeenCalledTimes(1);
      expect(await preparePreview()).toBe(false);
    }
    fireEvent.click(confirm.getByRole("button", { name: action }));
    expect(input.value).toBe(action === "放弃" ? "原文" : "未能保存的第二稿");
  }
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  expect((await reopenNotes()).input.value).toBe("原文");
  expect(write).toHaveBeenCalledTimes(1);
});

test("处理草稿时同作详情才加载完成，新稿与恢复写入须串行", async () => {
  const { fail, write } = await leaveWriting();
  await fail();
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  const enter = await drawer.findByRole("button", { name: "进入详情页" });
  const get = commands.workGet;
  let load!: () => void;
  const ready = new Promise<void>((resolve) => {
    load = resolve;
  });
  vi.spyOn(commands, "workGet").mockImplementationOnce(async (args) => {
    const before = await get(args);
    await ready;
    return before;
  });
  fireEvent.click(enter);
  fireEvent.click(recoverButton());
  const prompt = await recoverDialog();
  let release!: () => void;
  const waiting = new Promise<void>((resolve) => {
    release = resolve;
  });
  write.mockImplementationOnce(async (args) => {
    await waiting;
    return { notes: args.notes, notesUpdatedAt: 100 };
  });
  fireEvent.click(prompt.getByRole("button", { name: "保存" }));
  expect(write).toHaveBeenCalledTimes(2);
  await act(async () => load());
  const editor =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  expect(screen.queryByRole("button", { name: "放弃草稿" })).toBeNull();
  fireEvent.change(editor, { target: { value: "重开新稿" } });
  fireEvent.blur(editor);
  const before = write.mock.calls.length;
  await act(async () => {
    release();
    await finishWrites();
  });
  expect(before).toBe(2);
  expect(write).toHaveBeenCalledTimes(3);
  expect(editor.value).toBe("重开新稿");
});

test.each(["保存", "清空"] as const)(
  "重开未再修改的失败稿（%s），失焦与返回不自动提交",
  async (mode) => {
    const { fail, write } = await leaveWriting(mode);
    await fail();
    const { input, page } = await reopenNotes();
    fireEvent.focus(input);
    fireEvent.blur(input);
    expect(write).toHaveBeenCalledTimes(1);
    fireEvent.click(page.getByRole("button", { name: "返回" }));
    const cancel = await recoverDialog();
    fireEvent.click(cancel.getByRole("button", { name: "取消" }));
    expect(input.isConnected).toBe(true);
    expect(write).toHaveBeenCalledTimes(1);
    fireEvent.mouseDown(window, { button: 3 });
    fireEvent.click(
      (await recoverDialog()).getByRole("button", { name: "放弃" }),
    );
    await waitFor(() => expect(input.isConnected).toBe(false));
    expect((await reopenNotes()).input.value).toBe("原文");
    expect(write).toHaveBeenCalledTimes(1);
  },
);

test("重开清空失败稿，退出需本人确认，主动重新编辑后照常失焦保存", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const close = vi.spyOn(commands, "appWindowClose");
  const { fail, write } = await leaveWriting("清空");
  await fail();
  const { input } = await reopenNotes();
  await closeWindow();
  expect(write).toHaveBeenCalledTimes(1);
  const question = await recoverDialog();
  expect(question.getByText(/保存将清空/)).toBeTruthy();
  await answerNote("取消");
  expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
  expect(input.value).toBe("");
  fireEvent.change(input, { target: { value: "改写后照常失焦保存" } });
  fireEvent.blur(input);
  await act(async () => finishWrites());
  expect(write).toHaveBeenCalledTimes(2);
  expect(write).toHaveBeenLastCalledWith({
    workId: 1,
    notes: "改写后照常失焦保存",
  });
});

test("两部作品均离页后保存失败，逐份处理时取消保留剩下的草稿", async () => {
  const { fail, write } = await leaveWriting();
  await fail();
  const other = await reopenNotes(2);
  expect(other.input.value).toBe("");
  write.mockRejectedValueOnce({
    code: "busy",
    message: "另一部作品写入失败",
    retryable: true,
    detail: null,
  });
  fireEvent.change(other.input, { target: { value: "另一部作品草稿" } });
  fireEvent.blur(other.input);
  fireEvent.click(other.page.getByRole("button", { name: "返回" }));
  await screen.findByText(/2 份笔记未保存/);
  const leave = preparePreview();
  const first = await recoverDialog();
  expect(first.getByText(/00001/)).toBeTruthy();
  fireEvent.click(first.getByRole("button", { name: "保存" }));
  await screen.findByText(/00002.*笔记未能保存/);
  await answerNote("取消");
  expect(await leave).toBe(false);
  expect(screen.getByText(/1 份笔记未保存/)).toBeTruthy();
  expect((await commands.workGet({ workId: 1 })).notes).toBe(
    "未能保存的第二稿",
  );
  expect((await reopenNotes(2)).input.value).toBe("另一部作品草稿");
  expect(write.mock.calls.map(([args]) => args.workId)).toEqual([1, 2, 1]);
});

test("退出还在等待其他写入时详情接管失败稿，不能绕过确认", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { fail, write } = await leaveWriting();
  await fail();
  const close = vi.spyOn(commands, "appWindowClose");
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  const enter = await drawer.findByRole("button", { name: "进入详情页" });
  const get = commands.workGet;
  let load!: () => void;
  const ready = new Promise<void>((resolve) => {
    load = resolve;
  });
  vi.spyOn(commands, "workGet").mockImplementationOnce(async (args) => {
    await ready;
    return get(args);
  });
  fireEvent.click(enter);
  let finish!: () => void;
  trackWrite(
    new Promise<void>((resolve) => {
      finish = resolve;
    }),
  );
  await closeWindow();
  await act(async () => load());
  const editor =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  expect(editor.value).toBe("未能保存的第二稿");
  await act(async () => finish());
  expect(close).not.toHaveBeenCalled();
  await answerNote("取消");
  expect(close).toHaveBeenCalledExactlyOnceWith({ action: "cancel" });
  expect(write).toHaveBeenCalledTimes(1);
  expect(editor.value).toBe("未能保存的第二稿");
});

test("在途时作品已不可访问，保留比失败写入更新的未提交文本", async () => {
  const { input, reject, refresh, write } = await holdFirstNote();
  fireEvent.change(input, { target: { value: "未提交的最后输入" } });
  vi.spyOn(commands, "workGet").mockRejectedValue({
    code: "not_found",
    message: "作品已不可访问",
    detail: null,
    retryable: false,
  });
  await refresh(1);
  await waitFor(() => expect(input.isConnected).toBe(false));
  await act(async () => {
    const done = finishWrites();
    reject(new Error("旧稿失败"));
    await expect(done).rejects.toThrow("旧稿失败");
  });
  fireEvent.click(recoverButton());
  const recovery = await recoverDialog();
  fireEvent.click(recovery.getByRole("button", { name: "查看并编辑草稿" }));
  expect(recovery.getByRole<HTMLTextAreaElement>("textbox").value).toBe(
    "未提交的最后输入",
  );
  fireEvent.click(recovery.getByRole("button", { name: "放弃" }));
  expect(await preparePreview()).toBe(true);
  expect(write).toHaveBeenCalledTimes(1);
});

test("切换选择后失效的回执不在同号作品恢复草稿，也不继续旧队列", async () => {
  const { reject, write } = await leaveWriting();
  const prior = await reopenNotes();
  fireEvent.change(prior.input, { target: { value: "第二次编辑" } });
  fireEvent.blur(prior.input);
  fireEvent.click(prior.page.getByRole("button", { name: "返回" }));
  expect(write).toHaveBeenCalledTimes(1);
  const next = {
    ...sampleLibrary,
    libraryUid: "b".repeat(32),
    selectionEpoch: "2",
  };
  vi.spyOn(windowState, "boundLibrary").mockReturnValue(next);
  await act(async () => {
    const settled = finishWrites();
    reject(new Error("先前选择的写入已失效"));
    await expect(settled).rejects.toThrow("先前选择的写入已失效");
    await finishWrites();
  });
  expect(write).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  cleanup();
  const { input } = await openNotes("新资料库中的同号作品");
  expect(input.value).toBe("新资料库中的同号作品");
  expect(screen.queryByRole("button", { name: "处理草稿" })).toBeNull();
});

async function switchWhileWriting(initial: string, latest: string) {
  const { input, write, release } = await holdFirstNote(initial);
  const libraryUid = "b".repeat(32);
  const list = commands.librariesList;
  vi.spyOn(commands, "librariesList").mockImplementation(async () => {
    const catalog = await list();
    const source = catalog.libraries[0];
    catalog.libraries.push({
      ...source,
      libraryUid,
      order: 1,
      appearance: { ...source.appearance, displayName: "目标库" },
    });
    return catalog;
  });
  const prepare = vi
    .spyOn(commands, "libraryPrepare")
    .mockResolvedValue({ ticket: "7" });
  const commit = vi.spyOn(commands, "libraryCommit").mockResolvedValue({
    ...sampleLibrary,
    libraryUid,
    selectionEpoch: "2",
  });
  // 沿用菜单测试的文档边界，提交后仍可核对原库。
  vi.spyOn(windowState, "retireDesktop").mockImplementation(() => {});
  vi.spyOn(window.location, "reload").mockImplementation(() => {});
  if (latest !== input.value)
    fireEvent.change(input, { target: { value: latest } });
  const menu = screen.getByRole("button", { name: "切换资料库" });
  fireEvent.blur(input, { relatedTarget: menu });
  async function choose() {
    fireEvent.click(menu);
    fireEvent.click(
      await screen.findByRole("menuitemradio", { name: "目标库" }),
    );
  }
  await choose();
  expect(departing()).toBe(true);
  expect(prepare).not.toHaveBeenCalled();
  // 切换已开始，直接放行 IPC。让 onSaved 的状态更新和离开检查按生产顺序竞争。
  await act(async () => {
    release();
    await finishWrites();
  });
  return { input, write, prepare, commit, choose };
}

async function answerNote(decision: "取消" | "保存" | "放弃") {
  const question = within(
    await screen.findByRole("dialog", { name: "保存作品笔记？" }),
  );
  fireEvent.click(question.getByRole("button", { name: decision }));
  await waitFor(() => expect(departing()).toBe(false));
}

test.each(["原文", ""])(
  "切库等待第一稿时还原「%s」，取消后再保存才提交",
  async (initial) => {
    const { input, write, prepare, commit, choose } = await switchWhileWriting(
      initial,
      initial,
    );
    expect(prepare).not.toHaveBeenCalled();
    await answerNote("取消");
    expect(prepare).not.toHaveBeenCalled();
    expect(write).toHaveBeenCalledTimes(1);
    expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿");
    expect(input.value).toBe(initial);
    await choose();
    await answerNote("保存");
    expect(write.mock.calls.map(([args]) => args.notes)).toEqual([
      "第一稿",
      initial || null,
    ]);
    expect((await commands.workGet({ workId: 1 })).notes).toBe(initial || null);
    expect(prepare).toHaveBeenCalledExactlyOnceWith({
      libraryUid: "b".repeat(32),
    });
    expect(commit).toHaveBeenCalledExactlyOnceWith({ ticket: "7" });
  },
);

test("切库等待第一稿时改回原文，直接保存失败保留原文，重试后才提交", async () => {
  const { input, write, prepare, commit, choose } = await switchWhileWriting(
    "原文",
    "原文",
  );
  expect(prepare).not.toHaveBeenCalled();
  write.mockRejectedValueOnce(new Error("末稿写入失败"));
  await answerNote("保存");
  expect(write).toHaveBeenLastCalledWith({ workId: 1, notes: "原文" });
  expect(prepare).not.toHaveBeenCalled();
  expect(commit).not.toHaveBeenCalled();
  expect(input.value).toBe("原文");
  expect(input.readOnly).toBe(false);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿");
  await choose();
  await answerNote("保存");
  expect(write).toHaveBeenCalledTimes(3);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("原文");
  expect(commit).toHaveBeenCalledOnce();
});

test("切库等待第一稿时继续编辑，明确放弃后只保留第一稿", async () => {
  const { write, prepare, commit } = await switchWhileWriting("原文", "第二稿");
  expect(prepare).not.toHaveBeenCalled();
  await answerNote("放弃");
  expect(write).toHaveBeenCalledTimes(1);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿");
  expect(commit).toHaveBeenCalledOnce();
});

test("切库等待第一稿时没有继续编辑，不询问也不重写", async () => {
  const { write, commit } = await switchWhileWriting("原文", "第一稿");
  expect(screen.queryByRole("dialog", { name: "保存作品笔记？" })).toBeNull();
  expect(commit).toHaveBeenCalledOnce();
  expect(write).toHaveBeenCalledTimes(1);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿");
});

test("拆分预览等待第一稿时还原原文，取消不取预览，放弃后不再补写", async () => {
  const { input, write, release } = await holdFirstNote();
  fireEvent.change(input, { target: { value: "原文" } });
  const preview = vi.spyOn(commands, "partitionPreview");
  const plan = Promise.allSettled([
    previewTransfer({
      mode: "split",
      roots: ["1"],
      name: "拆出库",
      path: null,
    }),
  ]);
  await act(async () => {
    release();
    await finishWrites();
  });
  expect(preview).not.toHaveBeenCalled();
  await answerNote("取消");
  expect(await plan).toEqual([{ status: "fulfilled", value: undefined }]);
  expect(preview).not.toHaveBeenCalled();
  expect(input.value).toBe("原文");
  const retry = preparePreview();
  await answerNote("放弃");
  expect(await retry).toBe(true);
  expect(input.value).toBe("第一稿");
  fireEvent.blur(input);
  await finishWrites();
  expect(write).toHaveBeenCalledTimes(1);
});

test("排队第二稿后改回第一稿，不能将中间回执当作最终值", async () => {
  const { input, write, release } = await holdFirstNote();
  fireEvent.change(input, { target: { value: "第二稿" } });
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  fireEvent.change(input, { target: { value: "第一稿" } });
  const preview = preparePreview();
  await act(async () => {
    release();
    await finishWrites();
  });
  expect(input.value).toBe("第一稿");
  expect((await commands.workGet({ workId: 1 })).notes).toBe("第二稿");
  await answerNote("保存");
  expect(await preview).toBe(true);
  expect(write.mock.calls.map(([args]) => args.notes)).toEqual([
    "第一稿",
    "第二稿",
    "第一稿",
  ]);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿");
});

test("在途改回原文后旧写失败，停在当前库，已撤销的修改不遮挡远端新文", async () => {
  const { input, reject, refresh } = await holdFirstNote();
  const prepare = vi.spyOn(commands, "libraryPrepare");
  fireEvent.change(input, { target: { value: "原文" } });
  const leave = switchWithDeparture("b".repeat(32));
  await act(async () => {
    reject(new Error("旧写失败"));
    await expect(leave).rejects.toThrow("旧写失败");
  });
  expect(prepare).not.toHaveBeenCalled();
  expect(input.value).toBe("原文");
  await act(async () => {
    await commands.workSetNotes({ workId: 1, notes: "远端新文" });
  });
  await refresh(3);
  expect(input.value).toBe("远端新文");
});

test("旧页仍在保存时重开同作，手动改回重开时的原文也须本人决定", async () => {
  const { page, write, release } = await holdFirstNote();
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  fireEvent.click(await drawer.findByRole("button", { name: "进入详情页" }));
  const reopened =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  expect(reopened.value).toBe("原文");
  fireEvent.change(reopened, { target: { value: "另改" } });
  fireEvent.change(reopened, { target: { value: "原文" } });
  const leave = preparePreview();
  await act(async () => {
    release();
    await finishWrites();
  });
  expect(reopened.value).toBe("原文");
  await answerNote("保存");
  expect(await leave).toBe(true);
  expect(write.mock.calls.map(([args]) => args.notes)).toEqual([
    "第一稿",
    "原文",
  ]);
  expect((await commands.workGet({ workId: 1 })).notes).toBe("原文");
});

const closeWindow = () =>
  act(() => emitMockEvent(EVENTS.appCloseRequested, null));

test("退出挂起时拒绝继续编辑、切库和预览，重复关闭不跳过人工笔记，失败可重试", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { input } = await openNotes();
  const close = vi.spyOn(commands, "appWindowClose");
  let release!: () => void;
  const slow = new Promise<void>((resolve) => {
    release = resolve;
  });
  const write = vi
    .spyOn(commands, "workSetNotes")
    .mockImplementationOnce(async () => {
      await slow;
      throw {
        code: "busy",
        message: "写入稍后再试",
        detail: null,
        retryable: true,
      };
    });
  fireEvent.change(input, { target: { value: "待保存" } });
  fireEvent.keyDown(input, { key: "Tab" });
  fireEvent.blur(input);
  await closeWindow();
  expect(input.readOnly).toBe(true);
  expect(document.body.inert).toBe(true);
  fireEvent.change(input, { target: { value: "不应接受输入" } });
  expect(input.value).toBe("待保存");
  await expect(switchWithDeparture("b".repeat(32))).rejects.toThrow("正在处理");
  await expect(preparePreview()).rejects.toThrow("正在处理");
  await closeWindow();
  expect(close).not.toHaveBeenCalled();
  expect(write).toHaveBeenCalledTimes(1);
  await act(async () => {
    release();
    await slow;
  });
  await waitFor(() => expect(close).toHaveBeenCalledWith({ action: "cancel" }));
  expect(input.readOnly).toBe(false);
  expect(document.body.inert).toBe(false);
  expect(input.value).toBe("待保存");
  fireEvent.change(input, { target: { value: "重试最终稿" } });
  await closeWindow();
  await waitFor(() =>
    expect(close).toHaveBeenLastCalledWith({ action: "exit" }),
  );
  expect((await commands.workGet({ workId: 1 })).notes).toBe("重试最终稿");
  expect(write).toHaveBeenCalledTimes(2);
});

test.each(["第二稿", "原文"])(
  "已有慢写时退出也要提交最新输入「%s」",
  async (value) => {
    localStorage.setItem("benzi.ui.closeAction", "exit");
    const { input, write, release } = await holdFirstNote();
    const close = vi.spyOn(commands, "appWindowClose");
    fireEvent.change(input, { target: { value } });
    await closeWindow();
    expect(input.readOnly).toBe(true);
    expect(close).not.toHaveBeenCalled();
    await act(async () => {
      release();
      await finishWrites();
    });
    await waitFor(() => expect(close).toHaveBeenCalledWith({ action: "exit" }));
    expect(write.mock.calls.map(([args]) => args.notes)).toEqual([
      "第一稿",
      value,
    ]);
    expect((await commands.workGet({ workId: 1 })).notes).toBe(value);
  },
);

test("等待旧写入时撤回切库，退出也不可抢先，草稿不询问不写入", async () => {
  localStorage.setItem("benzi.ui.closeAction", "exit");
  const { input, writes } = await openNotes();
  const close = vi.spyOn(commands, "appWindowClose");
  fireEvent.change(input, { target: { value: "保留草稿" } });
  let release!: () => void;
  trackWrite(
    new Promise<void>((resolve) => {
      release = resolve;
    }),
  );
  const first = switchWithDeparture("b".repeat(32));
  await closeWindow();
  expect(close).toHaveBeenCalledWith({ action: "cancel" });
  const stay = switchWithDeparture(sampleLibrary.libraryUid);
  release();
  expect(await first).toBe(false);
  expect(await stay).toBe(false);
  expect(input.value).toBe("保留草稿");
  expect(writes()).toHaveLength(0);
  expect(screen.queryByRole("dialog", { name: "保存作品笔记？" })).toBeNull();
});

test("切库保存失败保留原笔记，允许重试", async () => {
  const { input } = await openNotes();
  const next = vi.fn(async () => {});
  vi.spyOn(commands, "workSetNotes").mockRejectedValueOnce(
    new Error("写入失败"),
  );
  fireEvent.change(input, { target: { value: "试写" } });
  for (const fail of [true, false]) {
    const leave = withDeparture(next);
    const question = within(
      await screen.findByRole("dialog", { name: "保存作品笔记？" }),
    );
    await act(async () => {
      fireEvent.click(question.getByRole("button", { name: "保存" }));
      if (fail) await expect(leave).rejects.toThrow("写入失败");
      else expect(await leave).toBe(true);
    });
    expect(input.value).toBe("试写");
    expect(next).toHaveBeenCalledTimes(fail ? 0 : 1);
  }
});

test("显示已有感想与更新时间，清空提交空值", async () => {
  const { input, page, writes } = await openNotes("原文");
  expect(input.value).toBe("原文");
  const heading = page.getByRole("heading", {
    name: "感想与笔记",
  }).parentElement!;
  const save = within(heading).getByRole("button", { name: "保存" });
  expect(save.hasAttribute("disabled")).toBe(true);
  expect(save.querySelector("svg")?.dataset.icon).toBe("save");
  const clear = within(heading).getByRole("button", { name: "清空" });
  expect(clear.querySelector("svg")?.dataset.icon).toBe("eraser");
  expect(clear.title).toBe("清空笔记");
  const detail = await commands.workGet({ workId: 1 });
  expect(
    page.getByText("更新于 " + displayDate(detail.notesUpdatedAt ?? null)),
  ).toBeTruthy();
  fireEvent.change(input, { target: { value: "草稿" } });
  fireEvent.click(page.getByRole("button", { name: "清空" }));
  await waitFor(() =>
    expect(page.queryByRole("button", { name: "清空" })).toBeNull(),
  );
  expect(input.value).toBe("");
  expect(writes().at(-1)?.[1]).toEqual({ args: { workId: 1, notes: null } });
});

test.each(["保存", "失焦", "Ctrl", "Cmd"])(
  "%s 保存感想，输入期间不写库",
  async (mode) => {
    const { input, page, writes } = await openNotes();
    fireEvent.change(input, { target: { value: "第一行\n第二行" } });
    expect(page.getByText("未保存")).toBeTruthy();
    expect(writes()).toHaveLength(0);
    if (mode === "保存")
      fireEvent.click(page.getByRole("button", { name: "保存" }));
    else if (mode === "失焦") fireEvent.blur(input);
    else
      fireEvent.keyDown(input, {
        key: "Enter",
        ctrlKey: mode === "Ctrl",
        metaKey: mode === "Cmd",
      });
    await page.findByText(/^更新于 /);
    expect(writes()).toEqual([
      ["work_set_notes", { args: { workId: 1, notes: "第一行\n第二行" } }],
    ]);
  },
);

test("感想保存失败报告错误并保留草稿，刷新后仍能重试", async () => {
  const { input, page, refresh } = await openNotes();
  vi.spyOn(commands, "workSetNotes").mockRejectedValueOnce({
    code: "invalid_argument",
    message: "感想保存失败",
    retryable: true,
    detail: null,
  });
  fireEvent.change(input, { target: { value: "待重试" } });
  fireEvent.blur(input);
  await expect(finishWrites()).rejects.toMatchObject({
    code: "invalid_argument",
  });
  await screen.findByText("感想保存失败");
  await refresh(1);
  await waitFor(() =>
    expect(page.queryByRole("heading", { name: /版本/ })).toBeNull(),
  );
  expect(input.value).toBe("待重试");
  fireEvent.click(page.getByRole("button", { name: "保存" }));
  await page.findByText(/^更新于 /);
});

test("保存期间继续输入并失焦时，串行保存最新草稿", async () => {
  const { input, page } = await openNotes();
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const original = commands.workSetNotes;
  const save = vi
    .spyOn(commands, "workSetNotes")
    .mockImplementationOnce(async (args) => {
      await pending;
      return original(args);
    });
  fireEvent.change(input, { target: { value: "第一稿" } });
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  expect(page.getByText("正在保存…")).toBeTruthy();
  expect(
    page.getByRole("button", { name: "保存" }).hasAttribute("disabled"),
  ).toBe(true);
  expect(
    page.getByRole("button", { name: "清空" }).hasAttribute("disabled"),
  ).toBe(true);
  fireEvent.change(input, { target: { value: "第二稿" } });
  fireEvent.blur(input);
  expect(save).toHaveBeenCalledTimes(1);
  const drained = vi.fn();
  const barrier = finishWrites().then(drained);
  await Promise.resolve();
  expect(drained).not.toHaveBeenCalled();
  await act(async () => {
    release();
    await barrier;
  });
  expect(drained).toHaveBeenCalledTimes(1);
  await page.findByText(/^更新于 /);
  expect(save).toHaveBeenLastCalledWith({ workId: 1, notes: "第二稿" });
  expect(input.value).toBe("第二稿");
});

test("未编辑时跟随远端刷新，字符上限按 Unicode 码点计数", async () => {
  const { input } = await openNotes();
  await act(async () => {
    await commands.workSetNotes({ workId: 1, notes: "远端修改" });
  });
  await waitFor(() => expect(input.value).toBe("远端修改"));
  const full = "🌱".repeat(20_000);
  fireEvent.change(input, { target: { value: full + "字" } });
  expect(input.value === full).toBe(true);
});

test("保存时交由后端判断 Unicode 空白字符", async () => {
  const { input, page, writes } = await openNotes();
  // U+FEFF 不是 Rust trim 所认定的空白，不能在前端转为 null。
  fireEvent.change(input, { target: { value: "\uFEFF" } });
  fireEvent.blur(input);
  await page.findByText(/^更新于 /);
  expect(writes().at(-1)?.[1]).toEqual({
    args: { workId: 1, notes: "\uFEFF" },
  });
  expect(input.value).toBe("\uFEFF");
  // U+0085 属于 Unicode White_Space，后端会清空笔记和时间。
  fireEvent.change(input, { target: { value: "\u0085" } });
  fireEvent.blur(input);
  await waitFor(() => expect(input.value).toBe(""));
  expect(page.queryByText(/^更新于 /)).toBeNull();
});

test("远端刷新保留未保存草稿，切换作品后读取对应笔记", async () => {
  const { input, page, refresh } = await openNotes("作品一原文");
  await act(async () => {
    await commands.workSetNotes({ workId: 2, notes: "作品二原文" });
  });
  fireEvent.change(input, { target: { value: "作品一草稿" } });
  await act(async () => {
    await commands.workSetNotes({ workId: 1, notes: "远端新文" });
  });
  await refresh(2);
  await page.findByRole("heading", { name: /版本 2/ });
  expect(input.value).toBe("作品一草稿");
  fireEvent.blur(input);
  await page.findByText(/^更新于 /);
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  fireEvent.click(await screen.findByText("サンプル作品 00002"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  fireEvent.click(await drawer.findByRole("button", { name: "进入详情页" }));
  const other =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  expect(other.value).toBe("作品二原文");
  expect((await commands.workGet({ workId: 1 })).notes).toBe("作品一草稿");
});

test("保存期间重新进入同一作品，旧队列先于新页面保存完成", async () => {
  const { input, page } = await openNotes();
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const original = commands.workSetNotes;
  const save = vi
    .spyOn(commands, "workSetNotes")
    .mockImplementationOnce(async (args) => {
      const result = await original(args);
      await pending;
      return result;
    });
  fireEvent.change(input, { target: { value: "第一稿" } });
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  await waitFor(async () =>
    expect((await commands.workGet({ workId: 1 })).notes).toBe("第一稿"),
  );
  fireEvent.change(input, { target: { value: "第二稿" } });
  fireEvent.blur(input);
  fireEvent.click(page.getByRole("button", { name: "返回" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  fireEvent.click(await drawer.findByRole("button", { name: "进入详情页" }));
  const reopened =
    await screen.findByLabelText<HTMLTextAreaElement>("作品感想与笔记");
  fireEvent.change(reopened, { target: { value: "第三稿" } });
  fireEvent.blur(reopened);
  expect(save).toHaveBeenCalledTimes(1);
  await act(async () => release());
  await waitFor(async () =>
    expect((await commands.workGet({ workId: 1 })).notes).toBe("第三稿"),
  );
  expect(save.mock.calls.map(([args]) => args.notes)).toEqual([
    "第一稿",
    "第二稿",
    "第三稿",
  ]);
  expect(reopened.value).toBe("第三稿");
});

test("摘要半心评分、失败回滚并再次点击清除", async () => {
  const { drawer, invoke } = await summary();
  const tileRating = () =>
    document
      .querySelector('.tile-title[title="サンプル作品 00001"]')
      ?.closest(".tile-label")
      ?.querySelector(".rating-caption")?.textContent;
  const heart = drawer.getByRole("button", { name: "4 颗心" });
  const click = () => fireEvent.click(heart, { detail: 1, clientX: 1 });
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 20, 20),
  );
  const ready = () =>
    waitFor(() => expect(heart.getAttribute("aria-disabled")).toBe("false"));
  click();
  await ready();
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 1, rating: 7 },
  });
  expect(drawer.getByLabelText("当前评分").textContent).toBe("7 / 10");
  await waitFor(() => expect(tileRating()).toBe("7"));
  vi.spyOn(commands, "workSetRating").mockRejectedValueOnce({
    code: "invalid_argument",
    message: "评分保存失败",
    retryable: true,
    detail: null,
  });
  click();
  expect(drawer.getByLabelText("当前评分").textContent).toBe("未评分");
  await screen.findByText("评分保存失败");
  expect(drawer.getByLabelText("当前评分").textContent).toBe("7 / 10");
  expect(tileRating()).toBe("7");
  click();
  await ready();
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 1, rating: null },
  });
  expect(drawer.getByLabelText("当前评分").textContent).toBe("未评分");
  await waitFor(() => expect(tileRating()).toBe(""));
});

test("详情联想、加入系列、回车改卷号、失焦清空和移出", async () => {
  const { page } = await openNotes();
  const name = page.getByLabelText("系列名");
  fireEvent.focus(name);
  await waitFor(() =>
    expect(
      document.querySelector('datalist option[value="示例系列"]'),
    ).toBeTruthy(),
  );
  fireEvent.change(name, { target: { value: " 新系列 " } });
  fireEvent.change(page.getByLabelText("可选卷号"), { target: { value: "1" } });
  fireEvent.click(page.getByRole("button", { name: "加入" }));
  const volume = () => page.getByLabelText<HTMLInputElement>("卷号 新系列");
  await page.findByRole("button", { name: "新系列" });
  expect(volume().value).toBe("1");
  volume().focus();
  fireEvent.change(volume(), { target: { value: "2.5" } });
  fireEvent.keyDown(volume(), { key: "Enter" });
  const saved = async () =>
    (await commands.workGet({ workId: 1 })).series.find(
      (item) => item.name === "新系列",
    );
  await waitFor(async () => expect((await saved())?.ordinal).toBe(2.5));
  fireEvent.change(volume(), { target: { value: "" } });
  fireEvent.blur(volume());
  await waitFor(async () => expect((await saved())?.ordinal).toBeNull());
  fireEvent.click(page.getByRole("button", { name: "移出系列 新系列" }));
  await waitFor(async () => expect(await saved()).toBeUndefined());
  expect(page.queryByLabelText("卷号 新系列")).toBeNull();
});

test("详情统一改名与分类只提交一次，保留输入且不触发单部增删或历史导入", async () => {
  const { drawer, invoke } = await summary();
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  fireEvent.click(
    await screen.findByRole("button", {
      name: "修改本库标签「示例作者」，影响 30 部作品",
    }),
  );
  const modal = await screen.findByRole("dialog", { name: "修改本库标签" });
  const editor = within(modal);
  expect(editor.getByText(/同步更新 30 部作品/)).toBeTruthy();
  expect(editor.queryByText(/记住|仅修改|检查历史/)).toBeNull();
  const field = editor.getByRole("textbox", { name: "名称" });
  expect(field.hasAttribute("list")).toBe(false);
  fireEvent.change(field, { target: { value: "合成新名" } });
  fireEvent.click(modal);
  expect(field.isConnected).toBe(true);
  fireEvent.change(editor.getByLabelText("分类"), {
    target: { value: "circle" },
  });
  fireEvent.click(editor.getByText("保存"));
  await screen.findByRole("button", {
    name: "修改本库标签「合成新名」，影响 30 部作品",
  });
  const args = {
    libraryUid: sampleLibrary.libraryUid,
    tagId: 1,
    oldName: "示例作者",
    oldNamespace: "author",
    name: "合成新名",
    namespace: "circle",
  };
  expect(invoke.mock.calls.filter(([cmd]) => cmd === "tags_change")).toEqual([
    ["tags_change", { args: { ...args, token: null } }],
    ["tags_change", { args: { ...args, token: expect.any(String) } }],
  ]);
  expect(
    invoke.mock.calls.filter(([cmd]) =>
      [
        "work_add_tag",
        "work_add_existing_tag",
        "work_remove_tag",
        "local_mapping_save",
        "local_import_execute",
      ].includes(cmd),
    ),
  ).toHaveLength(0);
  fireEvent.click(
    screen.getByRole("button", {
      name: "修改本库标签「合成新名」，影响 30 部作品",
    }),
  );
  fireEvent.click(
    within(
      await screen.findByRole("dialog", { name: "修改本库标签" }),
    ).getByText("取消"),
  );
  expect(screen.queryByRole("dialog", { name: "修改本库标签" })).toBeNull();
});

test("批量选择上方打开作品菜单，侧键先收菜单再退出选择，最后才返回书架", async () => {
  const { page } = await openNotes();
  const local = await commands.localImportStatus();
  await act(async () => {
    await commands.localImportSave({
      libraryUid: local.libraryUid,
      enabled: true,
      onScan: false,
      confirmAuto: true,
      rules: { ...local.rules, content: "pending" },
    });
    await emitMockEvent(EVENTS.suggestionsChanged, { total: 1 });
  });
  const tagged = vi.spyOn(commands, "readingTagsSubmit");
  const trash = vi.spyOn(commands, "editionTrash");
  fireEvent.click(
    await page.findByRole("button", { name: "作品自带标签（4）" }),
  );
  const click = (name: string) =>
    fireEvent.click(page.getByRole("button", { name }));
  const back = () => fireEvent.mouseDown(window, { button: 3 });
  click("批量选择");
  click("选择 旅行");
  click("更多");
  const menu = screen.getByRole("menu", { name: "作品操作" });
  back();
  expect(menu.isConnected).toBe(false);
  expect(
    page
      .getByRole("button", { name: "选择 旅行" })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  back();
  expect(page.getByRole("button", { name: "批量选择" })).toBeTruthy();
  back();
  await screen.findByRole("listbox", { name: "封面墙" });
  expect(tagged).not.toHaveBeenCalled();
  expect(trash).not.toHaveBeenCalled();
});

test("详情草稿保留，动作回执同时更新正式、待选和候选", async () => {
  const { input, page } = await openNotes();
  const local = await commands.localImportStatus();
  await act(async () => {
    await commands.localImportSave({
      libraryUid: local.libraryUid,
      enabled: true,
      onScan: false,
      confirmAuto: true,
      rules: { ...local.rules, content: "pending" },
    });
    await emitMockEvent(EVENTS.suggestionsChanged, { total: 1 });
  });
  fireEvent.change(input, { target: { value: "留住我的草稿" } });
  fireEvent.click(
    await page.findByRole("button", { name: "作品自带标签（4）" }),
  );
  fireEvent.click(page.getByRole("button", { name: "添加 旅行" }));
  await page.findByRole("button", { name: "作品自带标签（3）" });
  const notices = within(screen.getByLabelText("通知"));
  expect(notices.getAllByText("已添加到本作")).toHaveLength(1);
  expect(page.queryByText("已添加到本作")).toBeNull();
  fireEvent.click(notices.getByRole("button", { name: "关闭通知" }));
  expect(notices.queryByText("已添加到本作")).toBeNull();
  expect(page.getByRole("button", { name: "删除 Tag 旅行" })).toBeTruthy();
  expect(page.queryByRole("button", { name: "添加 旅行" })).toBeNull();
  expect(input.isConnected).toBe(true);
  expect(input.value).toBe("留住我的草稿");
});

test("标签事件后详情重读临时失败，草稿和保存入口仍保留", async () => {
  const { input, refresh, writes } = await openNotes();
  fireEvent.change(input, { target: { value: "还在编辑" } });
  vi.spyOn(commands, "workGet").mockRejectedValueOnce({
    code: "busy",
    message: "繁忙",
    detail: null,
    retryable: true,
  });
  await refresh(3);
  await screen.findByText("繁忙");
  expect(input.isConnected).toBe(true);
  expect(input.value).toBe("还在编辑");
  fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
  await waitFor(() => expect(writes()).toHaveLength(1));
});

test("已有阅读快照下手动增删成功，旧请求晚到和新读取失败不覆盖正式区及笔记", async () => {
  const { input, page, refresh } = await openNotes();
  const local = await commands.localImportStatus();
  await act(async () => {
    await commands.localImportSave({
      libraryUid: local.libraryUid,
      enabled: true,
      onScan: false,
      confirmAuto: true,
      rules: { ...local.rules, content: "pending" },
    });
    await emitMockEvent(EVENTS.suggestionsChanged, { total: 1 });
  });
  await page.findByRole("button", { name: "作品自带标签（4）" });
  fireEvent.change(input, { target: { value: "仍在编辑" } });
  const real = commands.readingTagsGet;
  const before = await real({ workId: 1 });
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  vi.spyOn(commands, "readingTagsGet")
    .mockImplementationOnce(async () => {
      await pending;
      return before;
    })
    .mockRejectedValue({
      code: "busy",
      message: "稍后重读",
      detail: null,
      retryable: true,
    });
  await refresh(3);
  const name = page.getByLabelText("Tag 名称");
  fireEvent.change(name, { target: { value: "手加" } });
  fireEvent.click(page.getByRole("button", { name: "新建 Tag" }));
  fireEvent.change(screen.getByLabelText("新建分类"), {
    target: { value: "personal" },
  });
  await waitFor(() =>
    expect(screen.getByRole("button", { name: /确认新建/u })).toHaveProperty(
      "disabled",
      false,
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: /确认新建/u }));
  await page.findByText("稍后重读");
  await act(async () => release());
  expect(page.getByRole("button", { name: "删除 Tag 手加" })).toBeTruthy();
  vi.mocked(commands.readingTagsGet).mockImplementation(real);
  fireEvent.click(page.getByRole("button", { name: "重新读取" }));
  await page.findByRole("button", { name: "作品自带标签（4）" });
  vi.mocked(commands.readingTagsGet).mockRejectedValue({
    code: "busy",
    message: "重读失败",
    detail: null,
    retryable: true,
  });
  fireEvent.click(page.getByRole("button", { name: "删除 Tag 手加" }));
  await page.findByText("重读失败");
  expect(page.queryByRole("button", { name: "删除 Tag 手加" })).toBeNull();
  expect(input.value).toBe("仍在编辑");
});

function tagClick(button: HTMLElement, clientX: number, detail = 1) {
  const point = { clientX, clientY: 472, detail };
  fireEvent.mouseDown(button, point);
  fireEvent.mouseUp(button, point);
  return fireEvent.click(button, point);
}

test("详情编辑取消后不移除下层手动标签，正常移除后也不连删上移的另一条", async () => {
  const { drawer, invoke } = await summary();
  const workId = 1;
  const add = (name: string) =>
    commands.workAddTag({ workId, namespace: "content", name });
  const first = await add("手动甲");
  const second = await add("手动乙");
  const read = async () =>
    (await commands.workGet({ workId })).tags.map((entry) => entry.tag.id);
  const removed = () =>
    invoke.mock.calls.filter(([name]) => name === "work_remove_tag");
  const before = await read();
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  fireEvent.click(
    await screen.findByRole("button", { name: /修改本库标签「示例作者」/ }),
  );
  const editor = within(
    await screen.findByRole("dialog", { name: "修改本库标签" }),
  );
  tagClick(editor.getByRole("button", { name: "取消" }), 577);
  const one = screen.getByRole("button", { name: "删除 Tag 手动甲" });
  expect(tagClick(one, 577)).toBe(false);
  expect(tagClick(one, 587, 2)).toBe(false);
  expect(removed()).toHaveLength(0);
  expect(await read()).toEqual(before);
  tagClick(one, 607);
  const two = screen.getByRole("button", { name: "删除 Tag 手动乙" });
  await waitFor(() => expect(two).toHaveProperty("disabled", false));
  expect(tagClick(two, 607)).toBe(false);
  expect(removed()).toEqual([
    ["work_remove_tag", { args: { workId, tagId: first.tag.id } }],
  ]);
  expect(await read()).toEqual(before.filter((id) => id !== first.tag.id));
  expect(await read()).toContain(second.tag.id);
});

test.each([
  [711, 716],
  [711, 719],
  [711, 721],
  [708, 716],
  [622, 716],
])(
  "删除确认遮罩关闭后，按露出的按钮判断从 %i 到 %i 的两次普通点击",
  async (start, next) => {
    const { drawer } = await summary();
    const workId = 1;
    const { tag } = await commands.workAddTag({
      workId,
      namespace: "content",
      name: "手动甲",
    });
    const remove = vi.spyOn(commands, "workRemoveTag");
    const read = async () =>
      (await commands.workGet({ workId })).tags.map((entry) => entry.tag.id);
    const original = await read();
    fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
    const owner = await screen.findByRole("button", {
      name: "删除 Tag 示例作者",
    });
    const manual = screen.getByRole("button", { name: "删除 Tag 手动甲" });
    vi.spyOn(manual, "getBoundingClientRect").mockReturnValue(
      new DOMRect(709.72, 463, 13, 18),
    );
    tagClick(owner, 555);
    const dialog = await screen.findByRole("dialog", {
      name: /删除 Tag「示例作者」/,
    });
    tagClick(dialog, start);
    expect(dialog.isConnected).toBe(false);
    if (start !== 622) {
      expect(tagClick(manual, next)).toBe(false);
      expect(tagClick(manual, 711, 3)).toBe(false);
      expect(remove).not.toHaveBeenCalled();
      expect(await read()).toEqual(original);
      // 键盘独立激活仍可移除这一条。
      fireEvent.click(manual, { detail: 0 });
    } else {
      tagClick(manual, next);
    }
    await waitFor(async () =>
      expect(await read()).toEqual(original.filter((id) => id !== tag.id)),
    );
    expect(remove.mock.calls).toEqual([[{ workId, tagId: tag.id }]]);
  },
);

test("手动移除失败回滚，按在禁用的标签上不得移除后来露出的另一条", async () => {
  const { drawer } = await summary();
  const workId = 1;
  const add = (name: string) =>
    commands.workAddTag({ workId, namespace: "content", name });
  const first = await add("手动甲");
  const second = await add("手动乙");
  await add("手动丙");
  const read = async () =>
    (await commands.workGet({ workId })).tags.map((entry) => entry.tag.id);
  const before = await read();
  let fail!: () => void;
  const pending = new Promise<void>((resolve) => {
    fail = resolve;
  });
  const remove = vi
    .spyOn(commands, "workRemoveTag")
    .mockImplementationOnce(async () => {
      await pending;
      throw {
        code: "io",
        message: "合成删除失败",
        detail: null,
        retryable: true,
      };
    });
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const named = (name: string) =>
    screen.getByRole("button", { name: "删除 Tag 手动" + name });
  const one = await screen.findByRole("button", { name: "删除 Tag 手动甲" });
  tagClick(one, 577);
  await waitFor(() => expect(one.isConnected).toBe(false));
  const third = named("丙");
  expect(third).toHaveProperty("disabled", true);
  const point = { button: 0, clientX: 716, clientY: 472, pointerType: "touch" };
  fireEvent.pointerDown(third.querySelector("svg")!, point);
  fail();
  await screen.findByText("合成删除失败");
  expect(named("甲")).toBeTruthy();
  expect(named("乙")).toHaveProperty("disabled", false);
  fireEvent.pointerUp(third, point);
  expect(tagClick(named("乙"), 716)).toBe(false);
  const attempt = [{ workId, tagId: first.tag.id }];
  expect(remove.mock.calls).toEqual([attempt]);
  expect(await read()).toEqual(before);
  fireEvent.pointerDown(named("乙"), point);
  expect(tagClick(named("乙"), 716, 2)).toBe(true);
  await waitFor(async () =>
    expect(await read()).toEqual(before.filter((id) => id !== second.tag.id)),
  );
  expect(remove.mock.calls).toEqual([
    attempt,
    [{ workId, tagId: second.tag.id }],
  ]);
});

test("详情自动来源删除需单独确认，取消、失败重试和成功后读回只作用于原标签", async () => {
  const { drawer } = await summary();
  const remove = vi.spyOn(commands, "workRemoveTag").mockRejectedValueOnce({
    code: "io",
    message: "合成删除失败",
    retryable: true,
    detail: null,
  });
  const args = { workId: 1, tagId: 1 };
  const read = async () =>
    (await commands.workGet({ workId: 1 })).tags.map((entry) => entry.tag.id);
  const before = await read();
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const begin = async () => {
    tagClick(
      await screen.findByRole("button", { name: "删除 Tag 示例作者" }),
      555,
    );
    return within(
      await screen.findByRole("dialog", { name: /删除 Tag「示例作者」/ }),
    );
  };
  const cancel = await begin();
  expect(tagClick(cancel.getByRole("button", { name: "删除 Tag" }), 555)).toBe(
    false,
  );
  tagClick(cancel.getByRole("button", { name: "取消" }), 624);
  expect(
    tagClick(screen.getByRole("button", { name: "删除 Tag 示例作者" }), 624),
  ).toBe(false);
  expect(remove).not.toHaveBeenCalled();
  expect(await read()).toEqual(before);
  tagClick((await begin()).getByRole("button", { name: "删除 Tag" }), 675);
  await screen.findByText("合成删除失败");
  expect(remove.mock.calls).toEqual([[args]]);
  expect(await read()).toEqual(before);
  tagClick((await begin()).getByRole("button", { name: "删除 Tag" }), 675);
  await waitFor(async () =>
    expect(await read()).toEqual(before.filter((id) => id !== args.tagId)),
  );
  expect(remove.mock.calls).toEqual([[args], [args]]);
  expect(
    screen.queryByRole("button", { name: "删除 Tag 示例作者" }),
  ).toBeNull();
});

test("详情仅连续退格延续删除意图，点回、失焦、切分类、组字、取消和选项操作都打断", async () => {
  const { drawer, invoke } = await summary();
  fireEvent.click(drawer.getByRole("button", { name: "进入详情页" }));
  const input = await screen.findByRole("combobox", { name: "Tag 名称" });
  const press = (props = {}) =>
    fireEvent.keyDown(input, { key: "Backspace", ...props });
  const chip = (name: string) =>
    screen.getByRole("button", { name: "筛选 Tag " + name }).closest("li")!;
  const deleted = () =>
    invoke.mock.calls.filter(([k]) => k === "work_remove_tag");
  fireEvent.change(input, { target: { value: "待" } });
  fireEvent.click(await screen.findByRole("option", { name: /待读 · 个人/u }));
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  input.focus();
  const highlight = () =>
    expect(chip("待读").getAttribute("data-highlighted")).toBe("true");
  const active = () => chip("待读").getAttribute("data-highlighted") === "true";
  const combo = screen.getByLabelText("Tag 命名空间");
  for (const action of [
    "点击",
    "切换分类",
    "失焦",
    "窗口失焦",
    "组字",
    "229",
    "改回空稿",
    "Escape",
    "选中",
    "失效",
  ]) {
    fireEvent.click(input);
    if (["Escape", "选中", "失效"].includes(action))
      await screen.findByRole("option", { name: /待读 · 个人/u });
    press();
    highlight();
    if (action === "点击") fireEvent.click(input);
    if (action === "切换分类")
      for (const value of ["author", ""])
        fireEvent.change(combo, { target: { value } });
    if (action === "失焦") fireEvent.blur(input, { relatedTarget: combo });
    if (action === "窗口失焦") fireEvent.blur(window);
    if (action === "组字") {
      fireEvent.compositionStart(input);
      fireEvent.compositionEnd(input);
    }
    if (action === "229") press({ keyCode: 229 });
    if (action === "改回空稿")
      for (const value of ["山", ""])
        fireEvent.change(input, { target: { value } });
    if (action === "Escape") fireEvent.keyDown(input, { key: "Escape" });
    if (["选中", "失效"].includes(action)) {
      if (action === "失效")
        vi.spyOn(commands, "workAddExistingTag").mockRejectedValueOnce({
          code: "conflict",
          message: "数据存在冲突",
          detail: "本次凭据失效",
          retryable: false,
        });
      fireEvent.click(screen.getByRole("option", { name: /待读 · 个人/u }));
      await waitFor(() => expect(input).toHaveProperty("readOnly", false));
      if (action === "失效") await screen.findByText(/本次凭据失效/u);
    }
    expect(active(), action).toBe(false);
    press();
    highlight();
    press({ repeat: true });
    expect(deleted(), action).toEqual([]);
    fireEvent.keyDown(input, { key: "ArrowLeft" });
  }
  expect(
    (await commands.workGet({ workId: 1 })).tags.some((x) => x.tag.id === 3),
  ).toBe(true);
  press();
  press();
  await waitFor(() =>
    expect(deleted()).toEqual([
      ["work_remove_tag", { args: { workId: 1, tagId: 3 } }],
    ]),
  );
  await waitFor(() => expect(input).toHaveProperty("readOnly", false));
  expect(
    (await commands.workGet({ workId: 1 })).tags.some((x) => x.tag.id === 3),
  ).toBe(false);
  press();
  press();
  expect(
    await screen.findByRole("dialog", { name: /删除 Tag「示例属性」/u }),
  ).toBeTruthy();
  expect(deleted()).toHaveLength(1);
});
