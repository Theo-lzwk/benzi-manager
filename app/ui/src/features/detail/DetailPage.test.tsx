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
import { EVENTS, type WorkDetail, type OpenEditionResult } from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  clearMocks();
  localStorage.clear();
});

async function summary(save?: () => Promise<void>, versions = 3) {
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
test("摘要只显示信息、可筛选的只读标签、前三行和阅读与详情入口", async () => {
  const { drawer, invoke, refresh } = await summary();
  expect(drawer.getAllByRole("button", { name: /^打开第/ })).toHaveLength(15);
  fireEvent.click(drawer.getByRole("button", { name: "显示全部（共 25 页）" }));
  expect(drawer.getAllByRole("button", { name: /^打开第/ })).toHaveLength(25);
  expect(drawer.getByText("标签")).toBeTruthy();
  expect(drawer.queryByRole("combobox")).toBeNull();
  expect(drawer.queryByRole("button", { name: /删除标签/ })).toBeNull();
  expect(
    drawer.queryByRole("heading", { name: /版本|翻看|建议|文件夹|标签/ }),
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
  fireEvent.click(drawer.getByRole("button", { name: "筛选标签 示例作者" }));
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
  fireEvent.click(page.getByRole("button", { name: "删除标签 示例作者" }));
  const confirm = screen.getByRole("dialog", { name: /删除标签/ });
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
])("摘要%s建议后刷新标签和建议，空列表隐藏", async (label, command) => {
  const { drawer, invoke } = await summary();
  const list = drawer.getByRole("list", { name: "建议标签" });
  invoke.mockClear();
  fireEvent.click(
    within(list).getByRole("button", { name: label + "建议 测试署名" }),
  );
  await waitFor(() =>
    expect(drawer.queryByRole("list", { name: "建议标签" })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith(command, { args: { ids: [1] } });
  for (const name of ["work_get", "suggestions_for_work"])
    expect(invoke).toHaveBeenCalledWith(name, { args: { workId: 1 } });
  if (label === "接受")
    expect(
      await drawer.findByRole("button", { name: "筛选标签 测试署名" }),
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
