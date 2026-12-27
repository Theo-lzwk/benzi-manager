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
  for (const name of ["work_get", "suggestions_for_work"])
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

test("显示已有感想与更新时间，清空提交空值", async () => {
  const { input, page, writes } = await openNotes("原文");
  expect(input.value).toBe("原文");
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
  fireEvent.change(input, { target: { value: "第二稿" } });
  fireEvent.blur(input);
  expect(save).toHaveBeenCalledTimes(1);
  await act(async () => release());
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
    await screen.findByRole("button", { name: "编辑 Tag 示例作者" }),
  );
  const modal = await screen.findByRole("dialog", { name: "编辑作品 Tag" });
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
  await screen.findByRole("button", { name: "编辑 Tag 合成新名" });
  const args = {
    libraryUid: "synthetic",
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
        "work_remove_tag",
        "local_mapping_save",
        "local_import_execute",
      ].includes(cmd),
    ),
  ).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "编辑 Tag 合成新名" }));
  fireEvent.click(
    within(
      await screen.findByRole("dialog", { name: "编辑作品 Tag" }),
    ).getByText("取消"),
  );
  expect(screen.queryByRole("dialog", { name: "编辑作品 Tag" })).toBeNull();
});
